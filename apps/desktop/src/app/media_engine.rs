//! Media Engine playback backend: Windows Media Foundation MFPlay (`IMFPMediaPlayer`)
//! rendered into a child window that sits over the player page. Media Foundation
//! decodes with hardware acceleration when the graphics driver offers it and
//! handles the audio device, so the process stays light and the UI thread only
//! draws controls.
//!
//! MFPlay and MFStartup are loaded on the first Play, so launching the file
//! manager never loads the media stack.

#![allow(clippy::missing_safety_doc)]

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MediaEvent {
    /// Click on the picture: toggle play/pause.
    TogglePlay,
    /// Mouse wheel up: rewind (step comes from the player settings).
    WheelBack,
    /// Mouse wheel down: forward.
    WheelForward,
    /// Double click on the picture (or the PiP window): leave PiP.
    PipRestore,
    /// The X button on the small PiP window.
    PipClose,
    /// Leave fullscreen (overlay close button or Esc from the overlay).
    FullscreenExit,
    /// Stop playback (fullscreen overlay Stop button).
    StopPlayback,
    /// Fullscreen overlay: previous playlist item.
    Previous,
    /// Fullscreen overlay: next playlist item.
    Next,
    /// Fullscreen overlay volume/mute changed: (volume, muted).
    VolumeChanged(f32, bool),
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PlaybackState {
    pub playing: bool,
    pub position: f64,
    pub duration: f64,
    pub ended: bool,
    pub pip: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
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
    use std::time::{Duration, Instant};

    use windows::core::{BOOL, Interface, PCWSTR, s};
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, CreatePen,
        CreateRoundRectRgn, CreateSolidBrush, DEFAULT_CHARSET, DEFAULT_PITCH, DRAW_TEXT_FORMAT,
        DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW,
        Ellipse, EndPaint, FF_SWISS, FillRect, GetMonitorInfoW, GetStockObject, HDC, HFONT,
        InvalidateRect, LineTo, MONITORINFO, MONITOR_DEFAULTTONEAREST, MonitorFromWindow, MoveToEx,
        NULL_PEN, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, RoundRect, SelectObject, SetBkMode,
        SetTextColor, SetWindowRgn, TRANSPARENT,
    };
    use windows::Win32::Media::MediaFoundation::{
        IMFPMediaPlayer, MFP_MEDIAPLAYER_STATE_PAUSED,
        MFP_MEDIAPLAYER_STATE_PLAYING, MFP_MEDIAPLAYER_STATE_STOPPED,
        MFP_OPTION_NO_REMOTE_DESKTOP_OPTIMIZATION, MFP_POSITIONTYPE_100NS,
    };
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
    use windows::Win32::System::Variant::VT_I8;
    use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, GWLP_HWNDPARENT, GWL_EXSTYLE, GWL_STYLE, GetClientRect,
        GetCursorPos, HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindowVisible, KillTimer,
        RegisterClassW, SW_HIDE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_SHOWWINDOW, SendMessageW, SetForegroundWindow,
        SetTimer, SetWindowLongPtrW, SetWindowPos,
        ShowWindow, WINDOW_EX_STYLE, WM_ERASEBKGND, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
        WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SIZE,
        WM_TIMER, WNDCLASSW, WS_CLIPCHILDREN, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_POPUP, WS_VISIBLE, CS_DBLCLKS,
    };

    const PLAY_TIMER: usize = 1;
    const ATTACH_TIMER: usize = 2;
    const OVERLAY_TIMER: usize = 3;
    const PIP_CLOSE_SIZE: i32 = 28;
    const TOP_H: i32 = 44;
    const BOTTOM_H: i32 = 96;

    const HIT_NONE: u8 = 0;
    const HIT_SEEK: u8 = 1;
    const HIT_VOLUME: u8 = 2;
    const HIT_PREV: u8 = 3;
    const HIT_PLAY: u8 = 4;
    const HIT_STOP: u8 = 5;
    const HIT_NEXT: u8 = 6;
    const HIT_MUTE: u8 = 7;
    const HIT_FULLSCREEN: u8 = 8;
    const HIT_CLOSE: u8 = 9;
    const HIT_RESTORE: u8 = 10;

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
        last_placed: Option<(i32, i32, i32, i32)>,
        pip_close: isize,
        fullscreen: bool,
        fs_rect: Option<(i32, i32, i32, i32)>,
        top_bar: isize,
        bottom_bar: isize,
        top_visible: bool,
        bottom_visible: bool,
        overlay_hot: u8,
        overlay_drag: u8,
        overlay_press: u8,
        reveal_until: Option<Instant>,
        refresh_ticks: u8,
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
            if host.pip || host.fullscreen {
                return;
            }
            host.video_rect = None;
            host.visible = false;
            host.last_placed = None;
            Some(HWND(host.hwnd as *mut _))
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

    /// Keep the attached video window over the page placeholder while the app
    /// window moves or resizes. Called from the fast timer on the host window.
    fn apply_attachment() {
        let (hwnd, parent, rect, want_visible, pip, fullscreen, last_placed) = {
            let guard = lock_host();
            let Some(host) = guard.as_ref() else {
                return;
            };
            (
                host.hwnd,
                host.parent,
                host.video_rect.map(|(_, rect)| rect),
                host.visible,
                host.pip,
                host.fullscreen,
                host.last_placed,
            )
        };
        if pip || fullscreen || parent == 0 {
            return;
        }
        let handle = HWND(hwnd as *mut _);
        let owner = HWND(parent as *mut _);
        let minimized = unsafe { IsIconic(owner) }.as_bool();
        let rect = match rect {
            Some(rect) if want_visible && !minimized => rect,
            _ => {
                if last_placed.is_some() {
                    unsafe {
                        let _ = ShowWindow(handle, SW_HIDE);
                    }
                    if let Some(host) = lock_host().as_mut() {
                        host.last_placed = None;
                    }
                }
                return;
            }
        };
        let origin = unsafe {
            let mut origin = windows::Win32::Foundation::POINT { x: 0, y: 0 };
            let _ = windows::Win32::Graphics::Gdi::ClientToScreen(owner, &mut origin);
            origin
        };
        let desired = (
            origin.x + rect.x,
            origin.y + rect.y,
            rect.width.max(16),
            rect.height.max(9),
        );
        let first_show = last_placed.is_none();
        if last_placed == Some(desired) && !first_show && unsafe { IsWindowVisible(handle) }.as_bool() {
            return;
        }
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{
                GetWindow, GW_HWNDPREV, HWND_TOP, SWP_NOZORDER,
            };
            let previous = GetWindow(owner, GW_HWNDPREV)
                .ok()
                .filter(|candidate| !candidate.0.is_null() && candidate.0 as isize != hwnd);
            let above = previous.unwrap_or(HWND_TOP);
            let mut flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            if !first_show || previous.is_none() && above.0 as isize == hwnd {
                flags |= SWP_NOZORDER;
            }
            let insert_after = if first_show && previous.is_some() {
                Some(above)
            } else {
                None
            };
            let _ = SetWindowPos(
                handle,
                insert_after,
                desired.0,
                desired.1,
                desired.2,
                desired.3,
                flags,
            );
        }
        if let Some(host) = lock_host().as_mut() {
            if host.hwnd == hwnd && !host.pip {
                host.last_placed = Some(desired);
            }
        }
    }

    fn color(r: u8, g: u8, b: u8) -> COLORREF {
        COLORREF(u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16))
    }

    #[derive(Clone)]
    struct OverlaySnapshot {
        title: String,
        format: String,
        position: f64,
        duration: f64,
        playing: bool,
        volume: f32,
        muted: bool,
        hot: u8,
    }

    fn playback_timing() -> (f64, f64, bool) {
        let Some(player) = current_player() else {
            return (0.0, 0.0, false);
        };
        let position = unsafe { player.GetPosition(&MFP_POSITIONTYPE_100NS) }
            .ok()
            .map(|value| propvariant_seconds(&value))
            .unwrap_or(0.0);
        let duration = unsafe { player.GetDuration(&MFP_POSITIONTYPE_100NS) }
            .ok()
            .map(|value| propvariant_seconds(&value))
            .unwrap_or(0.0);
        let playing = unsafe { player.GetState() }
            .ok()
            .is_some_and(|state| state == MFP_MEDIAPLAYER_STATE_PLAYING);
        (position, duration, playing)
    }

    fn overlay_snapshot() -> OverlaySnapshot {
        let (path, volume, muted, hot) = {
            let guard = lock_host();
            let Some(host) = guard.as_ref() else {
                return OverlaySnapshot {
                    title: String::new(),
                    format: String::new(),
                    position: 0.0,
                    duration: 0.0,
                    playing: false,
                    volume: 1.0,
                    muted: false,
                    hot: HIT_NONE,
                };
            };
            (host.path.clone(), host.volume, host.muted, host.overlay_hot)
        };
        let (position, duration, playing) = playback_timing();
        let title = path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        let format = path
            .as_ref()
            .and_then(|path| path.extension())
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.to_ascii_uppercase())
            .unwrap_or_default();
        OverlaySnapshot {
            title,
            format,
            position,
            duration,
            playing,
            volume,
            muted,
            hot,
        }
    }

    fn format_clock(seconds: f64) -> String {
        let total = seconds.max(0.0) as u64;
        let hours = total / 3600;
        let minutes = (total % 3600) / 60;
        let secs = total % 60;
        format!("{hours:02}:{minutes:02}:{secs:02}")
    }

    fn seek_range(width: i32) -> (i32, i32) {
        let x2 = (width - 210).max(180);
        (18, x2)
    }

    fn volume_range(width: i32) -> (i32, i32) {
        let x2 = (width - 28).max(100);
        (x2 - 144, x2)
    }

    fn volume_icon_rect(width: i32) -> RECT {
        let (x1, _) = volume_range(width);
        RECT {
            left: x1 - 36,
            top: 8,
            right: x1 - 6,
            bottom: 34,
        }
    }

    fn top_restore_rect(width: i32) -> RECT {
        RECT {
            left: width - 88,
            top: 8,
            right: width - 54,
            bottom: 38,
        }
    }

    fn top_close_rect(width: i32) -> RECT {
        RECT {
            left: width - 50,
            top: 8,
            right: width - 14,
            bottom: 38,
        }
    }

    fn control_rect(width: i32, hit: u8) -> RECT {
        match hit {
            HIT_PREV => RECT {
                left: 16,
                top: 44,
                right: 56,
                bottom: 84,
            },
            HIT_PLAY => RECT {
                left: 60,
                top: 44,
                right: 100,
                bottom: 84,
            },
            HIT_STOP => RECT {
                left: 104,
                top: 44,
                right: 144,
                bottom: 84,
            },
            HIT_NEXT => RECT {
                left: 148,
                top: 44,
                right: 188,
                bottom: 84,
            },
            HIT_MUTE => RECT {
                left: width - 96,
                top: 44,
                right: width - 56,
                bottom: 84,
            },
            HIT_FULLSCREEN => RECT {
                left: width - 52,
                top: 44,
                right: width - 12,
                bottom: 84,
            },
            _ => RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
        }
    }

    fn top_hit_at(x: i32, y: i32, width: i32) -> u8 {
        let restore = top_restore_rect(width);
        if x >= restore.left && x <= restore.right && y >= restore.top && y <= restore.bottom {
            return HIT_RESTORE;
        }
        let rect = top_close_rect(width);
        if x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom {
            HIT_CLOSE
        } else {
            HIT_NONE
        }
    }

    fn bottom_hit_at(x: i32, y: i32, width: i32) -> u8 {
        if (8..=34).contains(&y) {
            let (vx1, vx2) = volume_range(width);
            if x >= vx1 - 4 && x <= vx2 + 4 {
                return HIT_VOLUME;
            }
            let icon = volume_icon_rect(width);
            if x >= icon.left && x <= icon.right {
                return HIT_MUTE;
            }
            let (sx1, sx2) = seek_range(width);
            if x >= sx1 - 8 && x <= sx2 + 8 {
                return HIT_SEEK;
            }
            return HIT_NONE;
        }
        if (42..=88).contains(&y) {
            for hit in [HIT_PREV, HIT_PLAY, HIT_STOP, HIT_NEXT, HIT_MUTE, HIT_FULLSCREEN] {
                let rect = control_rect(width, hit);
                if x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom {
                    return hit;
                }
            }
        }
        HIT_NONE
    }

    unsafe fn make_font(face: &str, height: i32, weight: i32) -> HFONT {
        let face = wide(face);
        unsafe {
            CreateFontW(
                height,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
                PCWSTR(face.as_ptr()),
            )
        }
    }

    unsafe fn fill_solid(hdc: HDC, left: i32, top: i32, right: i32, bottom: i32, fill: COLORREF) {
        unsafe {
            if right <= left || bottom <= top {
                return;
            }
            let brush = CreateSolidBrush(fill);
            let rect = RECT {
                left,
                top,
                right,
                bottom,
            };
            FillRect(hdc, &rect, brush);
            let _ = DeleteObject(brush.into());
        }
    }

    unsafe fn fill_round(
        hdc: HDC,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        radius: i32,
        fill: COLORREF,
    ) {
        unsafe {
            if right <= left || bottom <= top {
                return;
            }
            let brush = CreateSolidBrush(fill);
            let old_brush = SelectObject(hdc, brush.into());
            let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
            let _ = RoundRect(hdc, left, top, right, bottom, radius * 2, radius * 2);
            SelectObject(hdc, old_brush);
            SelectObject(hdc, old_pen);
            let _ = DeleteObject(brush.into());
        }
    }

    unsafe fn fill_circle(hdc: HDC, cx: i32, cy: i32, radius: i32, fill: COLORREF) {
        unsafe {
            let brush = CreateSolidBrush(fill);
            let old_brush = SelectObject(hdc, brush.into());
            let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
            let _ = Ellipse(hdc, cx - radius, cy - radius, cx + radius, cy + radius);
            SelectObject(hdc, old_brush);
            SelectObject(hdc, old_pen);
            let _ = DeleteObject(brush.into());
        }
    }

    unsafe fn draw_text(
        hdc: HDC,
        text: &str,
        mut rect: RECT,
        fill: COLORREF,
        font: HFONT,
        flags: DRAW_TEXT_FORMAT,
    ) {
        unsafe {
            if rect.right <= rect.left {
                return;
            }
            let mut wide: Vec<u16> = text.encode_utf16().collect();
            let old = SelectObject(hdc, font.into());
            SetTextColor(hdc, fill);
            SetBkMode(hdc, TRANSPARENT);
            DrawTextW(hdc, &mut wide, &mut rect, flags);
            SelectObject(hdc, old);
        }
    }

    unsafe fn paint_top(hdc: HDC, width: i32, height: i32, snap: &OverlaySnapshot) {
        unsafe {
            let bar_bg = color(13, 14, 18);
            let border = color(42, 45, 56);
            let text_main = color(242, 244, 249);
            let text_dim = color(196, 201, 214);
            let hover_bg = color(48, 51, 64);
            fill_solid(hdc, 0, 0, width, height, bar_bg);
            fill_solid(hdc, 0, height - 1, width, height, border);
            let brand_font = make_font("Segoe UI", -14, 600);
            let text_font = make_font("Segoe UI", -13, 400);
            let badge_font = make_font("Segoe UI", -11, 600);
            let icon_font = make_font("Segoe MDL2 Assets", -17, 400);
            fill_round(hdc, 14, 12, 19, 32, 2, color(104, 118, 242));
            draw_text(
                hdc,
                "Kestrel Media Engine",
                RECT {
                    left: 28,
                    top: 0,
                    right: 206,
                    bottom: height,
                },
                text_main,
                brand_font,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
            let badge_left = 210;
            let badge_right = (badge_left + 18 + snap.format.len() as i32 * 8)
                .clamp(badge_left + 40, width - 240);
            if !snap.format.is_empty() && badge_right > badge_left + 10 {
                fill_round(hdc, badge_left, 12, badge_right, 32, 4, color(38, 41, 53));
                draw_text(
                    hdc,
                    &snap.format,
                    RECT {
                        left: badge_left,
                        top: 0,
                        right: badge_right,
                        bottom: height,
                    },
                    text_dim,
                    badge_font,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
            let restore = top_restore_rect(width);
            let close = top_close_rect(width);
            let title_left = badge_right + 14;
            draw_text(
                hdc,
                &snap.title,
                RECT {
                    left: title_left,
                    top: 0,
                    right: (restore.left - 12).max(title_left),
                    bottom: height,
                },
                color(224, 228, 237),
                text_font,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            if snap.hot == HIT_RESTORE {
                fill_round(
                    hdc,
                    restore.left,
                    restore.top,
                    restore.right,
                    restore.bottom,
                    6,
                    hover_bg,
                );
            }
            draw_text(
                hdc,
                "\u{E73F}",
                RECT {
                    left: restore.left,
                    top: restore.top,
                    right: restore.right,
                    bottom: restore.bottom,
                },
                if snap.hot == HIT_RESTORE {
                    color(255, 255, 255)
                } else {
                    color(218, 222, 232)
                },
                icon_font,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            if snap.hot == HIT_CLOSE {
                fill_round(
                    hdc,
                    close.left,
                    close.top,
                    close.right,
                    close.bottom,
                    6,
                    hover_bg,
                );
            }
            draw_text(
                hdc,
                "\u{E8BB}",
                RECT {
                    left: close.left,
                    top: close.top,
                    right: close.right,
                    bottom: close.bottom,
                },
                if snap.hot == HIT_CLOSE {
                    color(255, 255, 255)
                } else {
                    color(218, 222, 232)
                },
                icon_font,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            let _ = DeleteObject(brand_font.into());
            let _ = DeleteObject(text_font.into());
            let _ = DeleteObject(badge_font.into());
            let _ = DeleteObject(icon_font.into());
        }
    }

    unsafe fn paint_bottom(hdc: HDC, width: i32, height: i32, snap: &OverlaySnapshot) {
        unsafe {
            let bar_bg = color(20, 21, 27);
            let border = color(42, 45, 56);
            let track = color(84, 88, 102);
            let seek_fill = color(238, 241, 248);
            let knob = color(250, 250, 252);
            let accent_vol = color(245, 197, 66);
            let icon_idle = color(214, 218, 228);
            let icon_hot = color(255, 255, 255);
            let hover_bg = color(49, 52, 65);
            fill_solid(hdc, 0, 0, width, height, bar_bg);
            fill_solid(hdc, 0, 0, width, 1, border);
            let icon_font = make_font("Segoe MDL2 Assets", -18, 400);
            let time_font = make_font("Consolas", -14, 400);

            // Seek line
            let (sx1, sx2) = seek_range(width);
            let sy = 21;
            fill_solid(hdc, sx1, sy - 1, sx2, sy + 2, track);
            let frac = if snap.duration > 0.0 {
                (snap.position / snap.duration).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            let kx = sx1 + ((sx2 - sx1) as f32 * frac).round() as i32;
            fill_solid(hdc, sx1, sy - 1, kx.max(sx1), sy + 2, seek_fill);
            fill_circle(hdc, kx, sy, 5, knob);

            // Volume line and speaker
            let icon = volume_icon_rect(width);
            if snap.hot == HIT_MUTE {
                fill_round(
                    hdc,
                    icon.left,
                    icon.top,
                    icon.right,
                    icon.bottom,
                    5,
                    hover_bg,
                );
            }
            draw_text(
                hdc,
                if snap.muted { "\u{E74F}" } else { "\u{E767}" },
                RECT {
                    left: icon.left,
                    top: icon.top,
                    right: icon.right,
                    bottom: icon.bottom,
                },
                if snap.hot == HIT_MUTE {
                    icon_hot
                } else {
                    icon_idle
                },
                icon_font,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            let (vx1, vx2) = volume_range(width);
            fill_solid(hdc, vx1, sy - 1, vx2, sy + 2, track);
            let vfrac = snap.volume.clamp(0.0, 1.0);
            let vx = vx1 + ((vx2 - vx1) as f32 * vfrac).round() as i32;
            fill_solid(
                hdc,
                vx1,
                sy - 1,
                vx.max(vx1),
                sy + 2,
                if snap.muted {
                    color(120, 124, 138)
                } else {
                    accent_vol
                },
            );
            fill_circle(hdc, vx.max(vx1), sy, 5, knob);

            // Transport controls
            for hit in [HIT_PREV, HIT_PLAY, HIT_STOP, HIT_NEXT, HIT_MUTE, HIT_FULLSCREEN] {
                let rect = control_rect(width, hit);
                let cx = (rect.left + rect.right) / 2;
                let cy = (rect.top + rect.bottom) / 2;
                if snap.hot == hit {
                    fill_round(hdc, rect.left, rect.top, rect.right, rect.bottom, 7, hover_bg);
                }
                let glyph = match hit {
                    HIT_PREV => "\u{E892}",
                    HIT_PLAY => {
                        if snap.playing {
                            "\u{E769}"
                        } else {
                            "\u{E768}"
                        }
                    }
                    HIT_STOP => "\u{E71A}",
                    HIT_NEXT => "\u{E893}",
                    HIT_MUTE => {
                        if snap.muted {
                            "\u{E74F}"
                        } else {
                            "\u{E767}"
                        }
                    }
                    _ => "\u{E73F}",
                };
                if hit == HIT_PLAY {
                    let disc = if snap.hot == HIT_PLAY {
                        color(98, 112, 242)
                    } else {
                        color(74, 84, 186)
                    };
                    fill_circle(hdc, cx, cy, 16, disc);
                }
                draw_text(
                    hdc,
                    glyph,
                    RECT {
                        left: rect.left,
                        top: rect.top,
                        right: rect.right,
                        bottom: rect.bottom,
                    },
                    if hit == HIT_PLAY || snap.hot == hit {
                        icon_hot
                    } else {
                        icon_idle
                    },
                    icon_font,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
            let time_text = format!(
                "{} / {}",
                format_clock(snap.position),
                format_clock(snap.duration)
            );
            draw_text(
                hdc,
                &time_text,
                RECT {
                    left: 200,
                    top: 44,
                    right: (width - 108).max(360),
                    bottom: 84,
                },
                color(232, 235, 242),
                time_font,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
            let _ = DeleteObject(icon_font.into());
            let _ = DeleteObject(time_font.into());
            let _ = height;
        }
    }

    unsafe fn paint_overlay(hwnd: HWND, is_top: bool) {
        unsafe {
            let mut paint = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut paint);
            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);
            let width = client.right.max(1);
            let height = client.bottom.max(1);
            let snap = overlay_snapshot();
            if is_top {
                paint_top(hdc, width, height, &snap);
            } else {
                paint_bottom(hdc, width, height, &snap);
            }
            let _ = EndPaint(hwnd, &paint);
        }
    }

    fn overlay_seek_at(x: i32, width: i32) {
        let (_, duration, _) = playback_timing();
        if duration <= 0.0 {
            return;
        }
        let (sx1, sx2) = seek_range(width);
        let span = (sx2 - sx1).max(1) as f32;
        let frac = ((x - sx1) as f32 / span).clamp(0.0, 1.0);
        seek(f64::from(frac) * duration);
    }

    fn overlay_volume_at(x: i32, width: i32) {
        let (vx1, vx2) = volume_range(width);
        let span = (vx2 - vx1).max(1) as f32;
        let volume = ((x - vx1) as f32 / span).clamp(0.0, 1.0);
        if let Some(host) = lock_host().as_mut() {
            host.volume = volume;
            host.muted = false;
        }
        if let Some(player) = current_player() {
            apply_sound(&player, volume, false);
        }
    }

    fn toggle_overlay_mute() {
        let (volume, muted) = {
            let mut guard = lock_host();
            let Some(host) = guard.as_mut() else {
                return;
            };
            host.muted = !host.muted;
            (host.volume, host.muted)
        };
        if let Some(player) = current_player() {
            apply_sound(&player, volume, muted);
        }
        push_event(MediaEvent::VolumeChanged(volume, muted));
    }

    fn client_size(hwnd: HWND) -> (i32, i32) {
        let mut rect = RECT::default();
        unsafe {
            let _ = GetClientRect(hwnd, &mut rect);
        }
        (rect.right.max(1), rect.bottom.max(1))
    }

    fn overlay_activate(hit: u8) {
        match hit {
            HIT_MUTE => toggle_overlay_mute(),
            HIT_PLAY => {
                toggle();
            }
            HIT_STOP => push_event(MediaEvent::StopPlayback),
            HIT_PREV => push_event(MediaEvent::Previous),
            HIT_NEXT => push_event(MediaEvent::Next),
            HIT_FULLSCREEN | HIT_CLOSE | HIT_RESTORE => {
                push_event(MediaEvent::FullscreenExit);
            }
            _ => {}
        }
    }

    fn overlay_mouse_down(hwnd: HWND, is_top: bool, x: i32, y: i32) {
        let (width, _) = client_size(hwnd);
        let hit = if is_top {
            top_hit_at(x, y, width)
        } else {
            bottom_hit_at(x, y, width)
        };
        match hit {
            HIT_NONE => {}
            HIT_SEEK => {
                if let Some(host) = lock_host().as_mut() {
                    host.overlay_drag = 1;
                    host.overlay_hot = HIT_SEEK;
                }
                unsafe {
                    let _ = SetCapture(hwnd);
                }
                overlay_seek_at(x, width);
            }
            HIT_VOLUME => {
                if let Some(host) = lock_host().as_mut() {
                    host.overlay_drag = 2;
                    host.overlay_hot = HIT_VOLUME;
                }
                unsafe {
                    let _ = SetCapture(hwnd);
                }
                overlay_volume_at(x, width);
            }
            other => {
                if let Some(host) = lock_host().as_mut() {
                    host.overlay_press = other;
                    host.overlay_hot = other;
                }
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
        }
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }

    fn overlay_mouse_move(hwnd: HWND, is_top: bool, x: i32, y: i32) {
        let (width, _) = client_size(hwnd);
        let (drag, current_hot) = {
            let guard = lock_host();
            let Some(host) = guard.as_ref() else {
                return;
            };
            (host.overlay_drag, host.overlay_hot)
        };
        if drag == 1 {
            overlay_seek_at(x, width);
        } else if drag == 2 {
            overlay_volume_at(x, width);
        } else {
            let hit = if is_top {
                top_hit_at(x, y, width)
            } else {
                bottom_hit_at(x, y, width)
            };
            if hit != current_hot {
                if let Some(host) = lock_host().as_mut() {
                    host.overlay_hot = hit;
                }
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            return;
        }
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }

    fn overlay_mouse_up(hwnd: HWND, is_top: bool, x: i32, y: i32) {
        let (drag, press) = {
            let mut guard = lock_host();
            let Some(host) = guard.as_mut() else {
                return;
            };
            let drag = host.overlay_drag;
            let press = host.overlay_press;
            host.overlay_drag = 0;
            host.overlay_press = 0;
            (drag, press)
        };
        if drag == 0 && press == 0 {
            return;
        }
        unsafe {
            let _ = ReleaseCapture();
        }
        if drag == 2 {
            let (volume, muted) = lock_host()
                .as_ref()
                .map(|host| (host.volume, host.muted))
                .unwrap_or((1.0, false));
            push_event(MediaEvent::VolumeChanged(volume, muted));
        } else if drag == 0 && press != 0 {
            let (width, _) = client_size(hwnd);
            let hit = if is_top {
                top_hit_at(x, y, width)
            } else {
                bottom_hit_at(x, y, width)
            };
            if hit == press {
                overlay_activate(press);
            }
        }
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }

    unsafe extern "system" fn overlay_msg(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        is_top: bool,
    ) -> LRESULT {
        match message {
            WM_MOUSEACTIVATE => LRESULT(3),
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                unsafe { paint_overlay(hwnd, is_top) };
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                overlay_mouse_move(hwnd, is_top, x, y);
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                overlay_mouse_down(hwnd, is_top, x, y);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                overlay_mouse_up(hwnd, is_top, x, y);
                LRESULT(0)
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
            _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
        }
    }

    unsafe extern "system" fn top_overlay_wndproc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { overlay_msg(hwnd, message, wparam, lparam, true) }
    }

    unsafe extern "system" fn bottom_overlay_wndproc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { overlay_msg(hwnd, message, wparam, lparam, false) }
    }

    fn ensure_overlay_windows() -> (isize, isize) {
        if let Some((top, bottom)) = lock_host()
            .as_ref()
            .map(|host| (host.top_bar, host.bottom_bar))
            .filter(|(top, bottom)| *top != 0 && *bottom != 0)
        {
            return (top, bottom);
        }
        let created = unsafe {
            let Ok(instance) = GetModuleHandleW(None) else {
                return (0, 0);
            };
            let create = |name: &str,
                          proc: unsafe extern "system" fn(
                HWND,
                u32,
                WPARAM,
                LPARAM,
            ) -> LRESULT|
             -> isize {
                let class_name = wide(name);
                let class = WNDCLASSW {
                    style: CS_DBLCLKS,
                    lpfnWndProc: Some(proc),
                    hInstance: instance.into(),
                    lpszClassName: PCWSTR(class_name.as_ptr()),
                    ..Default::default()
                };
                let _ = RegisterClassW(&class);
                let title = wide("Kestrel Media Controls");
                CreateWindowExW(
                    WINDOW_EX_STYLE(
                        WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0,
                    ),
                    PCWSTR(class_name.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    WS_POPUP,
                    0,
                    0,
                    10,
                    10,
                    None,
                    None,
                    Some(instance.into()),
                    None,
                )
                .map(|hwnd| hwnd.0 as isize)
                .unwrap_or(0)
            };
            (
                create("dfe-media-top", top_overlay_wndproc),
                create("dfe-media-bottom", bottom_overlay_wndproc),
            )
        };
        if let Some(host) = lock_host().as_mut() {
            if host.top_bar == 0 {
                host.top_bar = created.0;
            }
            if host.bottom_bar == 0 {
                host.bottom_bar = created.1;
            }
            (host.top_bar, host.bottom_bar)
        } else {
            created
        }
    }

    fn sync_overlays() {
        let info = {
            let guard = lock_host();
            let Some(host) = guard.as_ref() else {
                return;
            };
            if !host.fullscreen {
                return;
            }
            (
                host.fs_rect,
                host.top_bar,
                host.bottom_bar,
                host.top_visible,
                host.bottom_visible,
                host.overlay_drag,
                host.reveal_until,
            )
        };
        let Some((rx, ry, rw, rh)) = info.0 else {
            return;
        };
        let mut cursor = windows::Win32::Foundation::POINT { x: 0, y: 0 };
        unsafe {
            let _ = GetCursorPos(&mut cursor);
        }
        let cx = cursor.x - rx;
        let cy = cursor.y - ry;
        let now = Instant::now();
        let reveal = info.6.is_some_and(|until| now < until);
        let top_want = reveal || (cx >= 0 && cx <= rw && cy >= 0 && cy <= 64);
        let bottom_want =
            reveal || info.5 != 0 || (cx >= 0 && cx <= rw && cy >= rh - 120 && cy <= rh + 4);
        let (top_bar, bottom_bar) = (info.1, info.2);
        if top_bar != 0 && top_want != info.3 {
            unsafe {
                let handle = HWND(top_bar as *mut _);
                if top_want {
                    let _ = SetWindowPos(
                        handle,
                        Some(HWND_TOPMOST),
                        rx,
                        ry,
                        rw,
                        TOP_H,
                        SWP_SHOWWINDOW | SWP_NOACTIVATE,
                    );
                } else {
                    let _ = ShowWindow(handle, SW_HIDE);
                }
            }
            if let Some(host) = lock_host().as_mut() {
                host.top_visible = top_want;
            }
        }
        if bottom_bar != 0 && bottom_want != info.4 {
            unsafe {
                let handle = HWND(bottom_bar as *mut _);
                if bottom_want {
                    let _ = SetWindowPos(
                        handle,
                        Some(HWND_TOPMOST),
                        rx,
                        ry + rh - BOTTOM_H,
                        rw,
                        BOTTOM_H,
                        SWP_SHOWWINDOW | SWP_NOACTIVATE,
                    );
                } else {
                    let _ = ShowWindow(handle, SW_HIDE);
                }
            }
            if let Some(host) = lock_host().as_mut() {
                host.bottom_visible = bottom_want;
            }
        }
        if bottom_bar != 0 && bottom_want {
            unsafe {
                let _ = InvalidateRect(Some(HWND(bottom_bar as *mut _)), None, false);
            }
        }
    }

    fn raise_overlays() {
        let info = {
            let guard = lock_host();
            let Some(host) = guard.as_ref() else {
                return;
            };
            (
                host.fullscreen,
                host.fs_rect,
                host.top_bar,
                host.bottom_bar,
                host.top_visible,
                host.bottom_visible,
            )
        };
        if !info.0 {
            return;
        }
        let Some((rx, ry, rw, rh)) = info.1 else {
            return;
        };
        unsafe {
            if info.2 != 0 && info.4 {
                let _ = SetWindowPos(
                    HWND(info.2 as *mut _),
                    Some(HWND_TOPMOST),
                    rx,
                    ry,
                    rw,
                    TOP_H,
                    SWP_SHOWWINDOW | SWP_NOACTIVATE,
                );
            }
            if info.3 != 0 && info.5 {
                let _ = SetWindowPos(
                    HWND(info.3 as *mut _),
                    Some(HWND_TOPMOST),
                    rx,
                    ry + rh - BOTTOM_H,
                    rw,
                    BOTTOM_H,
                    SWP_SHOWWINDOW | SWP_NOACTIVATE,
                );
            }
        }
    }

    fn invalidate_overlays() {
        let (fullscreen, top, bottom) = {
            let guard = lock_host();
            let Some(host) = guard.as_ref() else {
                return;
            };
            (host.fullscreen, host.top_bar, host.bottom_bar)
        };
        if !fullscreen {
            return;
        }
        unsafe {
            if top != 0 {
                let _ = InvalidateRect(Some(HWND(top as *mut _)), None, false);
            }
            if bottom != 0 {
                let _ = InvalidateRect(Some(HWND(bottom as *mut _)), None, false);
            }
        }
    }

    pub fn enter_fullscreen() {
        let parent = parent();
        if parent == 0 || lock_host().is_none() {
            return;
        }
        if is_pip() {
            exit_pip();
        }
        ensure_overlay_windows();
        let rect = unsafe {
            let owner = HWND(parent as *mut _);
            let monitor = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                (
                    info.rcMonitor.left,
                    info.rcMonitor.top,
                    info.rcMonitor.right - info.rcMonitor.left,
                    info.rcMonitor.bottom - info.rcMonitor.top,
                )
            } else {
                (0, 0, 1920, 1080)
            }
        };
        let hwnd = {
            let mut guard = lock_host();
            let Some(host) = guard.as_mut() else {
                return;
            };
            host.fullscreen = true;
            host.fs_rect = Some(rect);
            host.last_placed = None;
            host.overlay_hot = HIT_NONE;
            host.overlay_drag = 0;
            host.overlay_press = 0;
            host.refresh_ticks = 12;
            host.top_visible = false;
            host.bottom_visible = false;
            host.reveal_until = Some(Instant::now() + Duration::from_millis(1800));
            host.hwnd
        };
        if hwnd == 0 {
            return;
        }
        unsafe {
            let handle = HWND(hwnd as *mut _);
            SetWindowLongPtrW(handle, GWLP_HWNDPARENT, 0);
            SetWindowLongPtrW(handle, GWL_STYLE, (WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN).0 as isize);
            SetWindowLongPtrW(
                handle,
                GWL_EXSTYLE,
                (WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) as isize,
            );
            let _ = SetWindowPos(
                handle,
                Some(HWND_TOPMOST),
                rect.0,
                rect.1,
                rect.2,
                rect.3,
                SWP_SHOWWINDOW | SWP_NOACTIVATE,
            );
        }
        sync_overlays();
        invalidate_overlays();
        if let Some(player) = current_player() {
            unsafe {
                let _ = player.UpdateVideo();
            }
        }
    }

    pub fn exit_fullscreen() {
        let (hwnd, parent, top, bottom, was_fullscreen, has_rect) = {
            let mut guard = lock_host();
            let Some(host) = guard.as_mut() else {
                return;
            };
            let was_fullscreen = host.fullscreen;
            host.fullscreen = false;
            host.fs_rect = None;
            host.top_visible = false;
            host.bottom_visible = false;
            host.overlay_hot = HIT_NONE;
            host.overlay_drag = 0;
            host.overlay_press = 0;
            host.refresh_ticks = 12;
            host.reveal_until = None;
            host.visible = host.video_rect.is_some();
            host.last_placed = None;
            (
                host.hwnd,
                host.parent,
                host.top_bar,
                host.bottom_bar,
                was_fullscreen,
                host.video_rect.is_some(),
            )
        };
        if !was_fullscreen {
            return;
        }
        unsafe {
            if top != 0 {
                let _ = ShowWindow(HWND(top as *mut _), SW_HIDE);
            }
            if bottom != 0 {
                let _ = ShowWindow(HWND(bottom as *mut _), SW_HIDE);
            }
            if hwnd != 0 {
                let handle = HWND(hwnd as *mut _);
                if !has_rect {
                    let _ = ShowWindow(handle, SW_HIDE);
                }
                SetWindowLongPtrW(handle, GWLP_HWNDPARENT, parent);
                SetWindowLongPtrW(handle, GWL_STYLE, (WS_POPUP | WS_CLIPCHILDREN).0 as isize);
                SetWindowLongPtrW(
                    handle,
                    GWL_EXSTYLE,
                    (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize,
                );
                let _ = SetWindowPos(
                    handle,
                    Some(HWND_NOTOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE
                        | SWP_NOMOVE
                        | SWP_NOSIZE
                        | SWP_FRAMECHANGED
                        | SWP_SHOWWINDOW,
                );
            }
            if parent != 0 {
                let _ = SetForegroundWindow(HWND(parent as *mut _));
            }
        }
        apply_attachment();
        if let Some(player) = current_player() {
            unsafe {
                let _ = player.UpdateVideo();
            }
        }
    }

    pub fn is_fullscreen() -> bool {
        lock_host().as_ref().is_some_and(|host| host.fullscreen)
    }

    unsafe extern "system" fn close_wndproc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_PAINT => unsafe {
                let mut paint = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut paint);
                let brush = CreateSolidBrush(COLORREF(0x00242428));
                FillRect(hdc, &paint.rcPaint, brush);
                let _ = DeleteObject(brush.into());
                let pen = CreatePen(PS_SOLID, 2, COLORREF(0x00FFFFFF));
                let old = SelectObject(hdc, pen.into());
                let _ = MoveToEx(hdc, 9, 9, None);
                let _ = LineTo(hdc, 19, 19);
                let _ = MoveToEx(hdc, 19, 9, None);
                let _ = LineTo(hdc, 9, 19);
                SelectObject(hdc, old);
                let _ = DeleteObject(pen.into());
                let _ = EndPaint(hwnd, &paint);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                push_event(MediaEvent::PipClose);
                LRESULT(0)
            }
            WM_LBUTTONDOWN => LRESULT(0),
            _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
        }
    }

    fn ensure_pip_close() -> isize {
        if let Some(close) = lock_host()
            .as_ref()
            .map(|host| host.pip_close)
            .filter(|close| *close != 0)
        {
            return close;
        }
        let close = unsafe {
            let Ok(instance) = GetModuleHandleW(None) else {
                return 0;
            };
            let class_name = wide("dfe-media-pip-close");
            let class = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(close_wndproc),
                hInstance: instance.into(),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassW(&class);
            let title = wide("Close");
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0),
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP,
                0,
                0,
                PIP_CLOSE_SIZE,
                PIP_CLOSE_SIZE,
                None,
                None,
                Some(instance.into()),
                None,
            );
            let Ok(window) = window else {
                return 0;
            };
            let region = CreateRoundRectRgn(
                0,
                0,
                PIP_CLOSE_SIZE,
                PIP_CLOSE_SIZE,
                PIP_CLOSE_SIZE,
                PIP_CLOSE_SIZE,
            );
            let _ = SetWindowRgn(window, Some(region), true);
            window.0 as isize
        };
        if let Some(host) = lock_host().as_mut() {
            host.pip_close = close;
        }
        close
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
            WM_TIMER if wparam.0 == ATTACH_TIMER => {
                apply_attachment();
                let refresh = {
                    let mut guard = lock_host();
                    guard.as_mut().is_some_and(|host| {
                        if host.refresh_ticks > 0 {
                            host.refresh_ticks -= 1;
                            true
                        } else {
                            false
                        }
                    })
                };
                if refresh {
                    if let Some(player) = current_player() {
                        unsafe {
                            let _ = player.UpdateVideo();
                        }
                    }
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == OVERLAY_TIMER => {
                sync_overlays();
                LRESULT(0)
            }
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
                if is_fullscreen() {
                    push_event(MediaEvent::FullscreenExit);
                } else {
                    push_event(MediaEvent::PipRestore);
                }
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
            let _ = SetTimer(Some(hwnd), ATTACH_TIMER, 16, None);
            let _ = SetTimer(Some(hwnd), OVERLAY_TIMER, 50, None);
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
            last_placed: None,
            pip_close: 0,
            fullscreen: false,
            fs_rect: None,
            top_bar: 0,
            bottom_bar: 0,
            top_visible: false,
            bottom_visible: false,
            overlay_hot: HIT_NONE,
            overlay_drag: 0,
            overlay_press: 0,
            reveal_until: None,
            refresh_ticks: 0,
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
            if !host.fullscreen {
                host.video_rect = None;
            }
        }
        unsafe {
            let _ = SetTimer(Some(HWND(hwnd as *mut _)), PLAY_TIMER, 30, None);
        }
        let fullscreen = lock_host()
            .as_ref()
            .filter(|host| host.fullscreen)
            .and_then(|host| host.fs_rect.map(|rect| (host.hwnd, rect)));
        if let Some((host_hwnd, rect)) = fullscreen {
            unsafe {
                let _ = SetWindowPos(
                    HWND(host_hwnd as *mut _),
                    Some(HWND_TOPMOST),
                    rect.0,
                    rect.1,
                    rect.2,
                    rect.3,
                    SWP_SHOWWINDOW | SWP_NOACTIVATE,
                );
            }
            raise_overlays();
        }
        if let Some(host) = lock_host().as_mut() {
            host.refresh_ticks = 12;
        }
        invalidate_overlays();
        Ok(())
    }

    pub fn stop() {
        let (hwnd, parent, player, pip, close, fullscreen) = {
            let mut guard = lock_host();
            let Some(host) = guard.as_mut() else {
                return;
            };
            let fullscreen = host.fullscreen;
            host.path = None;
            host.pending_play = 0;
            if !fullscreen {
                host.video_rect = None;
                host.visible = false;
                host.last_placed = None;
            }
            let pip = host.pip;
            host.pip = false;
            (
                host.hwnd,
                host.parent,
                host.player.take(),
                pip,
                host.pip_close,
                fullscreen,
            )
        };
        let handle = HWND(hwnd as *mut _);
        unsafe {
            let _ = KillTimer(Some(handle), PLAY_TIMER);
            // Hiding before releasing the MFPlay interface avoids a stall while
            // the window is topmost fullscreen.
            let _ = ShowWindow(handle, SW_HIDE);
            if !fullscreen {
                if close != 0 {
                    let _ = ShowWindow(HWND(close as *mut _), SW_HIDE);
                }
                if pip && parent != 0 {
                    SetWindowLongPtrW(handle, GWLP_HWNDPARENT, parent);
                    let style = (WS_POPUP | WS_CLIPCHILDREN).0 as isize;
                    SetWindowLongPtrW(handle, GWL_STYLE, style);
                    let ex = (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize;
                    SetWindowLongPtrW(handle, GWL_EXSTYLE, ex);
                }
            }
        }
        if let Some(player) = player {
            // Dropping the interface tears the player down. Shutdown() can block
            // inside MFPlay while the video window is fullscreen.
            drop(player);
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
        let (reparent, changed) = {
            let mut guard = lock_host();
            let Some(host) = guard.as_mut() else {
                return;
            };
            if host.pip || host.fullscreen {
                return;
            }
            let mut reparent = None;
            if host.parent != parent {
                reparent = Some((HWND(host.hwnd as *mut _), parent));
                host.parent = parent;
                host.video_rect = None;
                host.last_placed = None;
            }
            let new_rect = visible.then_some((parent, rect));
            let changed = host.visible != visible || host.video_rect != new_rect;
            host.visible = visible;
            host.video_rect = new_rect;
            if !visible {
                host.last_placed = None;
            }
            (reparent, changed)
        };
        if let Some((hwnd, new_parent)) = reparent {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, new_parent);
            }
        }
        apply_attachment();
        if changed {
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
        {
            let mut guard = lock_host();
            let Some(host) = guard.as_mut() else {
                return;
            };
            host.pip = true;
            host.video_rect = None;
            host.last_placed = None;
        }
        let close = ensure_pip_close();
        let handle = HWND(hwnd as *mut _);
        let width = 420;
        let height = 236;
        unsafe {
            let screen_w = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
                windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN,
            );
            let screen_h = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
                windows::Win32::UI::WindowsAndMessaging::SM_CYSCREEN,
            );
            let x = (screen_w - width - 24).max(0);
            let y = (screen_h - height - 64).max(0);
            SetWindowLongPtrW(handle, GWLP_HWNDPARENT, 0);
            let style = (WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN).0 as isize;
            SetWindowLongPtrW(handle, GWL_STYLE, style);
            let ex = (if on_top { WS_EX_TOPMOST.0 } else { 0 }
                | WS_EX_TOOLWINDOW.0
                | WS_EX_NOACTIVATE.0) as isize;
            SetWindowLongPtrW(handle, GWL_EXSTYLE, ex);
            let _ = SetWindowPos(
                handle,
                if on_top {
                    Some(HWND_TOPMOST)
                } else {
                    Some(windows::Win32::UI::WindowsAndMessaging::HWND_TOP)
                },
                x,
                y,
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
            if close != 0 {
                let close_handle = HWND(close as *mut _);
                let close_ex = (if on_top { WS_EX_TOPMOST.0 } else { 0 }
                    | WS_EX_TOOLWINDOW.0
                    | WS_EX_NOACTIVATE.0) as isize;
                SetWindowLongPtrW(close_handle, GWL_EXSTYLE, close_ex);
                SetWindowLongPtrW(close_handle, GWLP_HWNDPARENT, hwnd);
                let _ = SetWindowPos(
                    close_handle,
                    if on_top {
                        Some(HWND_TOPMOST)
                    } else {
                        Some(windows::Win32::UI::WindowsAndMessaging::HWND_TOP)
                    },
                    x + width - PIP_CLOSE_SIZE - 10,
                    y + 10,
                    PIP_CLOSE_SIZE,
                    PIP_CLOSE_SIZE,
                    SWP_SHOWWINDOW | SWP_NOACTIVATE,
                );
            }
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
        let (hwnd, close) = {
            let mut guard = lock_host();
            let Some(host) = guard.as_mut() else {
                return;
            };
            host.pip = false;
            host.parent = parent;
            host.video_rect = None;
            host.visible = false;
            host.last_placed = None;
            (host.hwnd, host.pip_close)
        };
        let handle = HWND(hwnd as *mut _);
        unsafe {
            let style = (WS_POPUP | WS_CLIPCHILDREN).0 as isize;
            SetWindowLongPtrW(handle, GWL_STYLE, style);
            let ex = (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize;
            SetWindowLongPtrW(handle, GWL_EXSTYLE, ex);
            SetWindowLongPtrW(handle, GWLP_HWNDPARENT, parent);
            let _ = ShowWindow(handle, SW_HIDE);
            if close != 0 {
                let _ = ShowWindow(HWND(close as *mut _), SW_HIDE);
            }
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
    pub fn enter_fullscreen() {}
    pub fn exit_fullscreen() {}
    pub fn is_fullscreen() -> bool {
        false
    }
}

pub use imp::*;
