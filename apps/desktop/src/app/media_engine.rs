//! Media Engine playback backend: Windows Media Foundation MFPlay (`IMFPMediaPlayer`)
//! rendered into a child window that sits over the player page. Media Foundation
//! decodes with hardware acceleration when the graphics driver offers it and
//! handles the audio device, so the process stays light and the UI thread only
//! draws controls.
//!
//! MFPlay and MFStartup are loaded on the first Play, so launching the file
//! manager never loads the media stack.

#![allow(clippy::missing_safety_doc)]

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaEvent {
    /// Click on the picture: toggle play/pause.
    TogglePlay,
    /// Mouse wheel up: rewind (step comes from the player settings).
    WheelBack,
    /// Mouse wheel down: forward.
    WheelForward,
    /// Double click on the picture (or the PiP window): leave PiP.
    PipRestore,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PlaybackState {
    pub playing: bool,
    pub position: f64,
    pub duration: f64,
    pub ended: bool,
    pub pip: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub struct VideoRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[cfg(windows)]
mod imp {
    use super::{MediaEvent, PlaybackState, VideoRect};
    use std::collections::VecDeque;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::sync::Mutex;

    use windows::core::{BOOL, Interface, PCWSTR, s};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Media::MediaFoundation::{
        IMFPMediaPlayer, MFP_MEDIAPLAYER_STATE_PAUSED,
        MFP_MEDIAPLAYER_STATE_PLAYING, MFP_MEDIAPLAYER_STATE_STOPPED,
        MFP_OPTION_NO_REMOTE_DESKTOP_OPTIMIZATION, MFP_POSITIONTYPE_100NS,
    };
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
    use windows::Win32::System::Variant::VT_I8;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, GWLP_HWNDPARENT, GWL_EXSTYLE, GWL_STYLE, HWND_TOPMOST,
        KillTimer, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_SHOWWINDOW,
        SendMessageW, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, WINDOW_EX_STYLE,
        WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_MOUSEWHEEL, WM_PAINT, WM_SIZE, WM_TIMER, WNDCLASSW,
        WS_CLIPCHILDREN, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
        CS_DBLCLKS,
    };

    const PLAY_TIMER: usize = 1;

    struct Host {
        hwnd: isize,
        parent: isize,
        player: Option<IMFPMediaPlayer>,
        path: Option<PathBuf>,
        pending_play: u32,
        start_at: Option<f64>,
        volume: f32,
        muted: bool,
        pip: bool,
        video_rect: Option<(isize, VideoRect)>,
        visible: bool,
    }

    // SAFETY: every MFPlay call runs on the window's UI thread; the COM pointer is
    // only moved in and out of the mutex to keep the borrow short.
    unsafe impl Send for Host {}

    static HOST: Mutex<Option<Host>> = Mutex::new(None);
    static EVENTS: Mutex<VecDeque<MediaEvent>> = Mutex::new(VecDeque::new());
    static PARENT_HWND: AtomicIsize = AtomicIsize::new(0);

    pub fn remember_parent(parent: isize) {
        if parent != 0 {
            PARENT_HWND.store(parent, Ordering::Relaxed);
        }
    }

    pub fn parent() -> isize {
        PARENT_HWND.load(Ordering::Relaxed)
    }

    pub fn hide_video() {
        let target = {
            let mut guard = lock_host();
            let Some(host) = guard.as_mut() else {
                return;
            };
            if host.pip {
                return;
            }
            host.video_rect = None;
            if host.visible {
                host.visible = false;
                Some(HWND(host.hwnd as *mut _))
            } else {
                None
            }
        };
        if let Some(hwnd) = target {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    fn lock_host() -> std::sync::MutexGuard<'static, Option<Host>> {
        HOST.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn push_event(event: MediaEvent) {
        EVENTS
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push_back(event);
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn propvariant_i8(value: i64) -> PROPVARIANT {
        let mut variant = PROPVARIANT::default();
        unsafe {
            let inner = &mut *variant.Anonymous.Anonymous;
            inner.vt = VT_I8;
            inner.Anonymous.hVal = value;
        }
        variant
    }

    fn propvariant_to_i64(variant: &PROPVARIANT) -> Option<i64> {
        unsafe {
            let inner = &*variant.Anonymous.Anonymous;
            if inner.vt == VT_I8 {
                Some(inner.Anonymous.hVal)
            } else if inner.vt == windows::Win32::System::Variant::VT_UI8 {
                Some(inner.Anonymous.uhVal as i64)
            } else {
                None
            }
        }
    }

    fn propvariant_seconds(variant: &PROPVARIANT) -> f64 {
        propvariant_to_i64(variant).map_or(0.0, |ticks| ticks as f64 / 1e7)
    }

    unsafe extern "system" fn wndproc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_TIMER if wparam.0 == PLAY_TIMER => {
                let Some(player) = current_player() else {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), PLAY_TIMER);
                    }
                    return LRESULT(0);
                };
                let ready = unsafe { player.GetMediaItem() }.is_ok();
                if ready {
                    let (volume, muted, start_at) = {
                        let mut guard = lock_host();
                        match guard.as_mut() {
                            Some(host) => (host.volume, host.muted, host.start_at.take()),
                            None => (1.0, false, None),
                        }
                    };
                    unsafe {
                        let _ = player.SetVolume(volume.clamp(0.0, 1.0));
                        let _ = player.SetMute(muted);
                        if let Some(seconds) = start_at {
                            let position = propvariant_i8((seconds.max(0.0) * 1e7) as i64);
                            let _ = player.SetPosition(&MFP_POSITIONTYPE_100NS, &position);
                        }
                        let _ = player.Play();
                        let _ = player.UpdateVideo();
                    }
                    if let Some(host) = lock_host().as_mut() {
                        host.pending_play = 0;
                    }
                    unsafe {
                        let _ = KillTimer(Some(hwnd), PLAY_TIMER);
                    }
                } else {
                    let give_up = {
                        let mut guard = lock_host();
                        match guard.as_mut() {
                            Some(host) => {
                                host.pending_play = host.pending_play.saturating_sub(1);
                                host.pending_play == 0
                            }
                            None => true,
                        }
                    };
                    if give_up {
                        unsafe {
                            let _ = KillTimer(Some(hwnd), PLAY_TIMER);
                        }
                    }
                }
                LRESULT(0)
            }
            WM_SIZE | WM_PAINT => {
                if let Some(player) = current_player() {
                    unsafe {
                        let _ = player.UpdateVideo();
                    }
                }
                unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) as u16) as i16;
                if delta > 0 {
                    push_event(MediaEvent::WheelBack);
                } else if delta < 0 {
                    push_event(MediaEvent::WheelForward);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                push_event(MediaEvent::TogglePlay);
                LRESULT(0)
            }
            WM_LBUTTONDBLCLK => {
                push_event(MediaEvent::PipRestore);
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
        }
    }

    fn current_player() -> Option<IMFPMediaPlayer> {
        lock_host()
            .as_ref()
            .and_then(|host| host.player.clone())
    }

    type MfpCreate = unsafe extern "system" fn(
        PCWSTR,
        BOOL,
        windows::Win32::Media::MediaFoundation::MFP_CREATION_OPTIONS,
        *mut core::ffi::c_void,
        HWND,
        *mut *mut core::ffi::c_void,
    ) -> windows::core::HRESULT;

    fn mf_create() -> Option<MfpCreate> {
        use std::sync::OnceLock;
        static CREATE: OnceLock<Option<MfpCreate>> = OnceLock::new();
        *CREATE.get_or_init(|| unsafe {
            let platform = LoadLibraryW(windows::core::w!("mfplat.dll")).ok()?;
            if let Some(startup) = GetProcAddress(platform, s!("MFStartup")) {
                let startup: unsafe extern "system" fn(u32, u32) -> windows::core::HRESULT =
                    std::mem::transmute(startup);
                let _ = startup(
                    windows::Win32::Media::MediaFoundation::MF_VERSION,
                    windows::Win32::Media::MediaFoundation::MFSTARTUP_FULL,
                );
            }
            let play = LoadLibraryW(windows::core::w!("mfplay.dll")).ok()?;
            let function = GetProcAddress(play, s!("MFPCreateMediaPlayer"))?;
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                MfpCreate,
            >(function))
        })
    }

    fn ensure_host(parent: isize) -> Result<isize, String> {
        {
            let mut guard = lock_host();
            if let Some(host) = guard.as_mut() {
                if !host.pip && host.parent != parent {
                    unsafe {
                        SetWindowLongPtrW(HWND(host.hwnd as *mut _), GWLP_HWNDPARENT, parent);
                    }
                    host.parent = parent;
                }
                return Ok(host.hwnd);
            }
        }
        // Create the window without holding the mutex: CreateWindowExW sends
        // WM_SIZE / WM_PAINT to our wndproc, which reads the host state.
        let handle = unsafe {
            let instance = GetModuleHandleW(None).map_err(|error| error.to_string())?;
            let class_name = wide("dfe-media-host");
            let class = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(wndproc),
                hInstance: instance.into(),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassW(&class);
            let title = wide("Kestrel Media Engine");
            // An owned top-level popup, not a child window: GPUI paints its window
            // through a swapchain, which sits over child windows.
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0),
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP | WS_CLIPCHILDREN,
                0,
                0,
                16,
                9,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .map_err(|error| format!("Could not create the video window: {error}"))?;
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, parent);
            hwnd.0 as isize
        };
        let mut guard = lock_host();
        if let Some(host) = guard.as_ref() {
            return Ok(host.hwnd);
        }
        *guard = Some(Host {
            hwnd: handle,
            parent,
            player: None,
            path: None,
            pending_play: 0,
            start_at: None,
            volume: 1.0,
            muted: false,
            pip: false,
            video_rect: None,
            visible: false,
        });
        Ok(handle)
    }

    fn apply_sound(player: &IMFPMediaPlayer, volume: f32, muted: bool) {
        unsafe {
            let _ = player.SetVolume(volume.clamp(0.0, 1.0));
            let _ = player.SetMute(muted);
        }
    }

    pub fn play(
        path: &Path,
        start_at: Option<f64>,
        volume: f32,
        muted: bool,
    ) -> Result<(), String> {
        let parent = parent();
        if parent == 0 {
            return Err("The player window is not ready yet".to_string());
        }
        let hwnd = ensure_host(parent)?;
        let same = {
            let guard = lock_host();
            guard
                .as_ref()
                .is_some_and(|host| host.player.is_some() && host.path.as_deref() == Some(path))
        };
        if same {
            if let Some(player) = current_player() {
                if let Some(seconds) = start_at {
                    seek(seconds);
                }
                apply_sound(&player, volume, muted);
                if let Some(host) = lock_host().as_mut() {
                    host.volume = volume;
                    host.muted = muted;
                    host.start_at = None;
                }
                if unsafe { player.GetMediaItem() }.is_ok() {
                    unsafe {
                        let _ = player.Play();
                        let _ = player.UpdateVideo();
                        let _ = SetTimer(Some(HWND(hwnd as *mut _)), PLAY_TIMER, 30, None);
                    }
                } else if let Some(host) = lock_host().as_mut() {
                    host.pending_play = 200;
                    unsafe {
                        let _ = SetTimer(Some(HWND(hwnd as *mut _)), PLAY_TIMER, 30, None);
                    }
                }
                return Ok(());
            }
        }
        stop();
        let Some(create) = mf_create() else {
            return Err("Media Foundation is not available on this computer".to_string());
        };
        let wide_path = wide(&path.to_string_lossy());
        let mut raw: *mut core::ffi::c_void = std::ptr::null_mut();
        let result = unsafe {
            create(
                PCWSTR(wide_path.as_ptr()),
                BOOL(0),
                MFP_OPTION_NO_REMOTE_DESKTOP_OPTIMIZATION,
                std::ptr::null_mut(),
                HWND(hwnd as *mut _),
                &mut raw,
            )
        };
        if result.is_err() || raw.is_null() {
            return Err(format!(
                "Media Foundation could not open {}",
                path.file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.to_string_lossy().to_string())
            ));
        }
        let player = unsafe { IMFPMediaPlayer::from_raw(raw) };
        apply_sound(&player, volume, muted);
        {
            let mut guard = lock_host();
            let Some(host) = guard.as_mut() else {
                return Err("The video window is gone".to_string());
            };
            host.player = Some(player);
            host.path = Some(path.to_path_buf());
            host.pending_play = 200;
            host.start_at = start_at;
            host.volume = volume;
            host.muted = muted;
            host.video_rect = None;
        }
        unsafe {
            let _ = SetTimer(Some(HWND(hwnd as *mut _)), PLAY_TIMER, 30, None);
        }
        Ok(())
    }

    pub fn stop() {
        let (hwnd, player) = {
            let mut guard = lock_host();
            let Some(host) = guard.as_mut() else {
                return;
            };
            host.path = None;
            host.pending_play = 0;
            host.video_rect = None;
            (host.hwnd, host.player.take())
        };
        unsafe {
            let _ = KillTimer(Some(HWND(hwnd as *mut _)), PLAY_TIMER);
        }
        if let Some(player) = player {
            unsafe {
                let _ = player.Shutdown();
            }
        }
    }

    /// Position the video window over the placeholder; hidden when `visible` is false.
    pub fn set_video_rect(rect: VideoRect, visible: bool) {
        let parent = parent();
        if parent == 0 {
            return;
        }
        // Win32 calls send messages back to our wndproc, which locks HOST, so
        // decide under the lock and make the calls after it is released.
        let (show, move_window) = {
            let mut guard = lock_host();
            let Some(host) = guard.as_mut() else {
                return;
            };
            if host.pip {
                return;
            }
            let mut reparent = None;
            if host.parent != parent {
                reparent = Some((HWND(host.hwnd as *mut _), parent));
                host.parent = parent;
                host.video_rect = None;
            }
            let hwnd = HWND(host.hwnd as *mut _);
            let show = if host.visible != visible {
                host.visible = visible;
                Some((hwnd, visible))
            } else {
                None
            };
            let move_window = if visible {
                let key = (parent, rect);
                if host.video_rect == Some(key) {
                    None
                } else {
                    host.video_rect = Some(key);
                    Some((hwnd, rect, parent))
                }
            } else {
                None
            };
            drop(guard);
            if let Some((hwnd, new_parent)) = reparent {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, new_parent);
                }
            }
            if let Some((hwnd, show)) = show {
                unsafe {
                    let _ = ShowWindow(
                        hwnd,
                        if show { SW_SHOWNOACTIVATE } else { SW_HIDE },
                    );
                }
            }
            (show, move_window)
        };
        let _ = show;
        if let Some((hwnd, rect, parent)) = move_window {
            unsafe {
                let owner = HWND(parent as *mut _);
                let mut origin = windows::Win32::Foundation::POINT { x: 0, y: 0 };
                let _ = windows::Win32::Graphics::Gdi::ClientToScreen(owner, &mut origin);
                let above = windows::Win32::UI::WindowsAndMessaging::GetWindow(
                    owner,
                    windows::Win32::UI::WindowsAndMessaging::GW_HWNDPREV,
                )
                .ok()
                .filter(|candidate| !candidate.0.is_null())
                .unwrap_or(windows::Win32::UI::WindowsAndMessaging::HWND_TOP);
                let _ = SetWindowPos(
                    hwnd,
                    Some(above),
                    origin.x + rect.x,
                    origin.y + rect.y,
                    rect.width.max(16),
                    rect.height.max(9),
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
            if let Some(player) = current_player() {
                unsafe {
                    let _ = player.UpdateVideo();
                }
            }
        }
    }

    pub fn set_sound(volume: f32, muted: bool) {
        if let Some(host) = lock_host().as_mut() {
            host.volume = volume;
            host.muted = muted;
        }
        if let Some(player) = current_player() {
            apply_sound(&player, volume, muted);
        }
    }

    pub fn set_playing(playing: bool) {
        let Some(player) = current_player() else {
            return;
        };
        let ready = unsafe { player.GetMediaItem() }.is_ok();
        let hwnd = lock_host().as_ref().map(|host| host.hwnd);
        if playing {
            if ready {
                unsafe {
                    let _ = player.Play();
                    let _ = player.UpdateVideo();
                }
            } else if let (Some(hwnd), Some(host)) = (hwnd, lock_host().as_mut()) {
                host.pending_play = 200;
                unsafe {
                    let _ = SetTimer(Some(HWND(hwnd as *mut _)), PLAY_TIMER, 30, None);
                }
            }
        } else {
            if let Some(hwnd) = hwnd {
                unsafe {
                    let _ = KillTimer(Some(HWND(hwnd as *mut _)), PLAY_TIMER);
                }
            }
            if let Some(host) = lock_host().as_mut() {
                host.pending_play = 0;
            }
            unsafe {
                let _ = player.Pause();
            }
        }
    }

    pub fn toggle() -> bool {
        let Some(player) = current_player() else {
            return false;
        };
        let playing = unsafe { player.GetState() }
            .ok()
            .is_some_and(|state| state == MFP_MEDIAPLAYER_STATE_PLAYING);
        set_playing(!playing);
        !playing
    }

    pub fn seek(seconds: f64) {
        let Some(player) = current_player() else {
            return;
        };
        let duration = unsafe { player.GetDuration(&MFP_POSITIONTYPE_100NS) }
            .ok()
            .map(|value| propvariant_seconds(&value))
            .unwrap_or(0.0);
        let target = if duration > 0.0 {
            seconds.clamp(0.0, duration)
        } else {
            seconds.max(0.0)
        };
        let variant = propvariant_i8((target * 1e7) as i64);
        unsafe {
            let _ = player.SetPosition(&MFP_POSITIONTYPE_100NS, &variant);
        }
    }

    pub fn seek_by(delta: f64) -> f64 {
        let position = state().map(|state| state.position).unwrap_or(0.0);
        let target = (position + delta).max(0.0);
        seek(target);
        target
    }

    pub fn state() -> Option<PlaybackState> {
        let (player, pending_play, pip) = {
            let guard = lock_host();
            let host = guard.as_ref()?;
            (host.player.clone()?, host.pending_play > 0, host.pip)
        };
        unsafe {
            let playing_state = player.GetState().ok();
            let position = player
                .GetPosition(&MFP_POSITIONTYPE_100NS)
                .ok()
                .map(|value| propvariant_seconds(&value))
                .unwrap_or(0.0);
            let duration = player
                .GetDuration(&MFP_POSITIONTYPE_100NS)
                .ok()
                .map(|value| propvariant_seconds(&value))
                .unwrap_or(0.0);
            let playing = playing_state == Some(MFP_MEDIAPLAYER_STATE_PLAYING) || pending_play;
            let ended = playing_state == Some(MFP_MEDIAPLAYER_STATE_STOPPED)
                && duration > 0.0
                && position >= duration - 0.25;
            let _ = MFP_MEDIAPLAYER_STATE_PAUSED;
            Some(PlaybackState {
                playing,
                position,
                duration,
                ended,
                pip,
            })
        }
    }

    pub fn take_events() -> Vec<MediaEvent> {
        let mut queue = EVENTS.lock().unwrap_or_else(|error| error.into_inner());
        queue.drain(..).collect()
    }

    /// Float the video in a small window in the bottom-right corner.
    pub fn enter_pip(on_top: bool) {
        let Some(hwnd) = lock_host().as_ref().map(|host| host.hwnd) else {
            return;
        };
        let handle = HWND(hwnd as *mut _);
        unsafe {
            SetWindowLongPtrW(handle, GWLP_HWNDPARENT, 0);
            let style = (WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN).0 as isize;
            SetWindowLongPtrW(handle, GWL_STYLE, style);
            let ex = (if on_top { WS_EX_TOPMOST.0 } else { 0 }
                | WS_EX_TOOLWINDOW.0
                | WS_EX_NOACTIVATE.0) as isize;
            SetWindowLongPtrW(handle, GWL_EXSTYLE, ex);
            let screen_w = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
                windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN,
            );
            let screen_h = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
                windows::Win32::UI::WindowsAndMessaging::SM_CYSCREEN,
            );
            let width = 420;
            let height = 236;
            let _ = SetWindowPos(
                handle,
                if on_top { Some(HWND_TOPMOST) } else { None },
                (screen_w - width - 24).max(0),
                (screen_h - height - 64).max(0),
                width,
                height,
                SWP_SHOWWINDOW | SWP_NOACTIVATE,
            );
            let title = wide("Kestrel Media Engine - Picture in picture (double-click to return)");
            let mut rect = RECT::default();
            let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(handle, &mut rect);
            let _ = SendMessageW(
                handle,
                windows::Win32::UI::WindowsAndMessaging::WM_SETTEXT,
                None,
                Some(LPARAM(title.as_ptr() as isize)),
            );
        }
        if let Some(host) = lock_host().as_mut() {
            host.pip = true;
            host.video_rect = None;
        }
        if let Some(player) = current_player() {
            unsafe {
                let _ = player.UpdateVideo();
            }
        }
    }

    /// Return the video from PiP to the player page.
    pub fn exit_pip() {
        let parent = parent();
        if parent == 0 {
            return;
        }
        let Some(hwnd) = lock_host().as_ref().map(|host| host.hwnd) else {
            return;
        };
        let handle = HWND(hwnd as *mut _);
        unsafe {
            let style = (WS_POPUP | WS_CLIPCHILDREN).0 as isize;
            SetWindowLongPtrW(handle, GWL_STYLE, style);
            let ex = (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize;
            SetWindowLongPtrW(handle, GWL_EXSTYLE, ex);
            SetWindowLongPtrW(handle, GWLP_HWNDPARENT, parent);
            let _ = ShowWindow(handle, SW_HIDE);
        }
        if let Some(host) = lock_host().as_mut() {
            host.pip = false;
            host.parent = parent;
            host.video_rect = None;
        }
        if let Some(player) = current_player() {
            unsafe {
                let _ = player.UpdateVideo();
            }
        }
    }

    pub fn is_pip() -> bool {
        lock_host().as_ref().is_some_and(|host| host.pip)
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{MediaEvent, PlaybackState, VideoRect};
    use std::path::Path;

    pub fn remember_parent(_parent: isize) {}
    pub fn parent() -> isize {
        0
    }
    pub fn hide_video() {}
    pub fn play(
        _path: &Path,
        _start_at: Option<f64>,
        _volume: f32,
        _muted: bool,
    ) -> Result<(), String> {
        Err("Media playback is Windows-only".to_string())
    }
    pub fn stop() {}
    pub fn set_video_rect(_rect: VideoRect, _visible: bool) {}
    pub fn set_sound(_volume: f32, _muted: bool) {}
    pub fn set_playing(_playing: bool) {}
    pub fn toggle() -> bool {
        false
    }
    pub fn seek(_seconds: f64) {}
    pub fn seek_by(_delta: f64) -> f64 {
        0.0
    }
    pub fn state() -> Option<PlaybackState> {
        None
    }
    pub fn take_events() -> Vec<MediaEvent> {
        Vec::new()
    }
    pub fn enter_pip(_on_top: bool) {}
    pub fn exit_pip() {}
    pub fn is_pip() -> bool {
        false
    }
}

pub use imp::*;
