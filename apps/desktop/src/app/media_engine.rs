//! Media Engine playback backend: libmpv (mpv + FFmpeg) rendered into an owned
//! window that sits over the player page. mpv decodes every audio and video
//! codec, uses hardware decoding when the graphics driver offers it, handles
//! WASAPI audio, and tone maps or passes through HDR. Our own UI thread only
//! draws controls and overlays.
//!
//! mpv is created lazily on the first Play, so launching the file manager
//! never starts the media engine.

#![allow(clippy::missing_safety_doc)]

#[derive(Debug, Clone, PartialEq)]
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
    /// Files dropped on the video window (subtitle or media files).
    DropPaths(Vec<std::path::PathBuf>),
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

    use crate::app::mpv::Mpv;
    use std::sync::Arc;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, CreatePen,
        CreateRoundRectRgn, CreateSolidBrush, DEFAULT_CHARSET, DEFAULT_PITCH, DRAW_TEXT_FORMAT,
        DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW,
        Ellipse, EndPaint, FF_SWISS, FillRect, GetMonitorInfoW, GetStockObject, HDC, HFONT,
        InvalidateRect, LineTo, MONITORINFO, MONITOR_DEFAULTTONEAREST, MonitorFromWindow, MoveToEx,
        NULL_PEN, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, RoundRect, SelectObject, SetBkMode,
        SetTextColor, SetWindowRgn, TRANSPARENT,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
    use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
        GWLP_HWNDPARENT, GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetCursorPos, HMENU, HWND_NOTOPMOST,
        HWND_TOPMOST, IsIconic, IsWindowVisible, KillTimer, MENU_ITEM_FLAGS, MF_CHECKED, MF_GRAYED,
        MF_POPUP, MF_SEPARATOR, MF_STRING, RegisterClassW, SW_HIDE, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SendMessageW, SetForegroundWindow,
        SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON,
        TrackPopupMenu, WINDOW_EX_STYLE, WM_DROPFILES, WM_ERASEBKGND,
        WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
        WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONUP, WM_SIZE, WM_TIMER, WNDCLASSW, WS_CLIPCHILDREN,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE, CS_DBLCLKS,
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
        player: Option<Arc<Mpv>>,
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
        let position = player.get_f64("time-pos").unwrap_or(0.0);
        let duration = player.get_f64("duration").unwrap_or(0.0);
        let paused = player.get_bool("pause").unwrap_or(true);
        (position, duration, !paused)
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
        apply_sound(volume, false);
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
        apply_sound(volume, muted);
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

    unsafe extern "system" fn wndproc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_TIMER if wparam.0 == ATTACH_TIMER => {
                apply_attachment();
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == OVERLAY_TIMER => {
                sync_overlays();
                LRESULT(0)
            }
            WM_SIZE | WM_PAINT => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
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
            WM_RBUTTONUP => {
                open_track_menu(hwnd, None);
                LRESULT(0)
            }
            WM_DROPFILES => {
                let mut paths = Vec::new();
                unsafe {
                    let hdrop = HDROP(wparam.0 as *mut std::ffi::c_void);
                    let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
                    for index in 0..count {
                        let len = DragQueryFileW(hdrop, index, None) as usize;
                        if len == 0 {
                            continue;
                        }
                        let mut buffer = vec![0u16; len + 1];
                        let written = DragQueryFileW(hdrop, index, Some(buffer.as_mut_slice())) as usize;
                        paths.push(PathBuf::from(String::from_utf16_lossy(&buffer[..written])));
                    }
                    DragFinish(hdrop);
                }
                if !paths.is_empty() {
                    push_event(MediaEvent::DropPaths(paths));
                }
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
        }
    }

    fn current_player() -> Option<Arc<Mpv>> {
        lock_host()
            .as_ref()
            .and_then(|host| host.player.clone())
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
            DragAcceptFiles(hwnd, true);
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

    fn yes_no(value: bool) -> &'static str {
        if value { "yes" } else { "no" }
    }

    fn apply_sound(volume: f32, muted: bool) {
        if let Some(player) = current_player() {
            player.set(
                "volume",
                &format!("{:.2}", f64::from(volume.clamp(0.0, 1.0)) * 100.0),
            );
            player.set("mute", yes_no(muted));
        }
    }

    /// Create the mpv instance for the host window, or reuse the running one.
    fn ensure_player(hwnd: isize) -> Result<Arc<Mpv>, String> {
        if let Some(player) = current_player() {
            return Ok(player);
        }
        // mpv renders into our owned window and decodes every codec with
        // FFmpeg, using the GPU for video and WASAPI for sound.
        let wid = hwnd.to_string();
        let options: Vec<(&str, &str)> = vec![
            ("wid", wid.as_str()),
            ("hwdec", "auto-safe"),
            ("vo", "gpu"),
            ("gpu-api", "d3d11"),
            ("audio-fallback-to-null", "yes"),
            ("keep-open", "yes"),
            ("idle", "yes"),
            ("input-default-bindings", "no"),
            ("input-vo-keyboard", "no"),
            ("osc", "no"),
            ("osd-level", "0"),
            ("force-window", "no"),
            // HDR: use the window's HDR colorspace when the display supports
            // it, and tone map HDR to SDR otherwise.
            ("target-colorspace-hint", "yes"),
            ("tone-mapping", "bt.2390"),
            ("hdr-compute-peak", "yes"),
            // Subtitles are drawn by mpv over the picture: embedded tracks and
            // sidecar files (.srt/.ass/.vtt) load automatically.
            ("sub-auto", "fuzzy"),
            ("sub-visibility", "yes"),
            ("sub-font-size", "40"),
            ("sub-border-size", "2"),
        ];
        let mpv = Mpv::new(&options).map_err(|error| format!("Media engine could not start: {error}"))?;
        let player = Arc::new(mpv);
        let mut guard = lock_host();
        let Some(host) = guard.as_mut() else {
            return Err("The video window is gone".to_string());
        };
        host.player = Some(player.clone());
        Ok(player)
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
        stop();
        let player = ensure_player(hwnd)?;
        apply_sound(volume, muted);
        {
            let mut guard = lock_host();
            let Some(host) = guard.as_mut() else {
                return Err("The video window is gone".to_string());
            };
            host.path = Some(path.to_path_buf());
            host.pending_play = 0;
            host.start_at = None;
            host.volume = volume;
            host.muted = muted;
            if !host.fullscreen {
                host.video_rect = None;
            }
        }
        let path_text = path.to_string_lossy().to_string();
        let options = start_at
            .filter(|seconds| *seconds > 0.0)
            .map(|seconds| format!("start={seconds:.3}"));
        let mut args = vec!["loadfile", path_text.as_str(), "replace", "-1"];
        if let Some(options) = options.as_deref() {
            args.push(options);
        }
        if let Err(error) = player.command(&args) {
            return Err(format!("Media engine could not open {}: {error}", path.display()));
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
                host.player.clone(),
                pip,
                host.pip_close,
                fullscreen,
            )
        };
        let handle = HWND(hwnd as *mut _);
        unsafe {
            let _ = KillTimer(Some(handle), PLAY_TIMER);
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
            let _ = player.command(&["stop"]);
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
        let _ = changed;
        apply_attachment();
    }

    /// Apply the HDR output mode and tone mapping curve to the live player.
    pub fn set_hdr(mode: &str, tone_mapping: &str) {
        let Some(player) = current_player() else {
            return;
        };
        let hint = if mode == "tonemap" { "no" } else { "yes" };
        player.set("target-colorspace-hint", hint);
        let curve = match mode {
            "tonemap" | "auto" => match tone_mapping {
                "hable" | "mobius" | "clip" | "spline" | "reinhard" => tone_mapping,
                _ => "bt.2390",
            },
            // Passthrough sends HDR as is; clipping only matters on SDR screens.
            _ => "clip",
        };
        player.set("tone-mapping", curve);
        player.set("hdr-compute-peak", yes_no(mode != "passthrough"));
    }

    pub fn set_sound(volume: f32, muted: bool) {
        if let Some(host) = lock_host().as_mut() {
            host.volume = volume;
            host.muted = muted;
        }
        apply_sound(volume, muted);
    }

    /// Apply the player's subtitle settings to the live mpv instance.
    pub fn apply_subtitles(enabled: bool, size: u32, delay_ms: i32) {
        let Some(player) = current_player() else {
            return;
        };
        player.set("sub-visibility", yes_no(enabled));
        // Player settings use UI pixels; mpv sizes subtitles against a 720p surface.
        player.set("sub-font-size", &(size.clamp(12, 120) * 2).to_string());
        player.set("sub-delay", &format!("{:.3}", f64::from(delay_ms) / 1000.0));
    }

    /// Load an external subtitle file and show it at once.
    pub fn add_subtitle(path: &Path) -> Result<(), String> {
        let Some(player) = current_player() else {
            return Err("No media is playing".to_string());
        };
        let text = path.to_string_lossy().to_string();
        player.command(&["sub-add", text.as_str(), "select"])
    }

    struct TrackRow {
        id: i64,
        label: String,
        selected: bool,
    }

    enum MenuAction {
        PlayPause,
        Stop,
        Audio(String),
        Subtitle(String),
    }

    /// Read mpv's track list for one kind ("audio" or "sub").
    fn read_tracks(player: &Mpv, wanted: &str) -> Vec<TrackRow> {
        let count = player
            .get_string("track-list/count")
            .and_then(|value| value.trim().parse::<usize>().ok())
            .unwrap_or(0);
        let mut rows = Vec::new();
        for index in 0..count {
            let kind = player
                .get_string(&format!("track-list/{index}/type"))
                .unwrap_or_default();
            if kind.trim() != wanted {
                continue;
            }
            let Some(id) = player
                .get_string(&format!("track-list/{index}/id"))
                .and_then(|value| value.trim().parse::<i64>().ok())
            else {
                continue;
            };
            let title = player
                .get_string(&format!("track-list/{index}/title"))
                .unwrap_or_default();
            let lang = player
                .get_string(&format!("track-list/{index}/lang"))
                .unwrap_or_default();
            let external = player
                .get_bool(&format!("track-list/{index}/external"))
                .unwrap_or(false);
            let selected = player
                .get_bool(&format!("track-list/{index}/selected"))
                .unwrap_or(false);
            let mut parts: Vec<String> = Vec::new();
            if !title.trim().is_empty() {
                parts.push(title.trim().to_string());
            }
            if !lang.trim().is_empty() {
                parts.push(lang.trim().to_uppercase());
            }
            let mut label = if parts.is_empty() {
                format!("Track {id}")
            } else {
                format!("Track {id}  ·  {}", parts.join(" · "))
            };
            if external {
                label.push_str("  (file)");
            }
            rows.push(TrackRow {
                id,
                label,
                selected,
            });
        }
        rows
    }

    fn menu_text(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn append_item(
        menu: HMENU,
        actions: &mut Vec<MenuAction>,
        text: &str,
        action: Option<MenuAction>,
        checked: bool,
    ) {
        let wide = menu_text(text);
        let id = match action {
            Some(action) => {
                let id = 100 + actions.len();
                actions.push(action);
                id
            }
            None => 0,
        };
        let mut flags: MENU_ITEM_FLAGS = MF_STRING;
        if checked {
            flags |= MF_CHECKED;
        }
        if id == 0 {
            flags |= MF_GRAYED;
        }
        unsafe {
            let _ = AppendMenuW(menu, flags, id, PCWSTR(wide.as_ptr()));
        }
    }

    fn append_submenu(menu: HMENU, text: &str, submenu: HMENU) {
        let wide = menu_text(text);
        unsafe {
            let _ = AppendMenuW(menu, MF_POPUP, submenu.0 as usize, PCWSTR(wide.as_ptr()));
        }
    }

    /// Build a popup menu listing audio or subtitle tracks from mpv.
    fn build_tracks_menu(
        player: &Mpv,
        wanted: &str,
        actions: &mut Vec<MenuAction>,
    ) -> Option<HMENU> {
        let menu = unsafe { CreatePopupMenu().ok()? };
        if wanted == "sub" {
            let current_off = player
                .get_string("sid")
                .map(|value| value.trim() == "no")
                .unwrap_or(false);
            append_item(
                menu,
                actions,
                "Off",
                Some(MenuAction::Subtitle("no".to_string())),
                current_off,
            );
        }
        let rows = read_tracks(player, wanted);
        if rows.is_empty() {
            append_item(menu, actions, "(none found)", None, false);
        }
        for row in rows {
            let action = if wanted == "audio" {
                MenuAction::Audio(row.id.to_string())
            } else {
                MenuAction::Subtitle(row.id.to_string())
            };
            append_item(menu, actions, &row.label, Some(action), row.selected);
        }
        Some(menu)
    }

    /// Native right-click menu drawn over the video window.
    fn open_track_menu(hwnd: HWND, kind: Option<&str>) {
        let Some(player) = current_player() else {
            return;
        };
        let mut actions: Vec<MenuAction> = Vec::new();
        let popup = match kind {
            Some("audio") => match build_tracks_menu(&player, "audio", &mut actions) {
                Some(menu) => menu,
                None => return,
            },
            Some(_) => match build_tracks_menu(&player, "sub", &mut actions) {
                Some(menu) => menu,
                None => return,
            },
            None => {
                let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
                    return;
                };
                append_item(menu, &mut actions, "Play / Pause", Some(MenuAction::PlayPause), false);
                append_item(menu, &mut actions, "Stop", Some(MenuAction::Stop), false);
                unsafe {
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                }
                if let Some(audio) = build_tracks_menu(&player, "audio", &mut actions) {
                    append_submenu(menu, "Audio", audio);
                }
                if let Some(subs) = build_tracks_menu(&player, "sub", &mut actions) {
                    append_submenu(menu, "Subtitles", subs);
                }
                unsafe {
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                }
                append_item(
                    menu,
                    &mut actions,
                    "Drop an .srt / .ass / .vtt file here to add subtitles",
                    None,
                    false,
                );
                menu
            }
        };
        let mut point = POINT::default();
        let command = unsafe {
            let _ = GetCursorPos(&mut point);
            let command = TrackPopupMenu(
                popup,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                Some(0),
                hwnd,
                None,
            );
            let _ = DestroyMenu(popup);
            command
        };
        let command = command.0;
        if command >= 100 {
            if let Some(action) = actions.get((command - 100) as usize) {
                match action {
                    MenuAction::PlayPause => push_event(MediaEvent::TogglePlay),
                    MenuAction::Stop => push_event(MediaEvent::StopPlayback),
                    MenuAction::Audio(id) => player.set("aid", id),
                    MenuAction::Subtitle(id) => player.set("sid", id),
                }
            }
        }
    }

    /// Open the audio/subtitle track menu at the mouse cursor (header buttons).
    pub fn show_menu(kind: Option<&str>) {
        let hwnd = lock_host()
            .as_ref()
            .map(|host| HWND(host.hwnd as *mut std::ffi::c_void));
        let Some(hwnd) = hwnd else {
            return;
        };
        open_track_menu(hwnd, kind);
    }

    pub fn set_playing(playing: bool) {
        let Some(player) = current_player() else {
            return;
        };
        player.set("pause", yes_no(!playing));
    }

    pub fn toggle() -> bool {
        let Some(player) = current_player() else {
            return false;
        };
        let paused = player.get_bool("pause").unwrap_or(true);
        let wanted_paused = !paused;
        player.set("pause", yes_no(wanted_paused));
        !wanted_paused
    }

    pub fn seek(seconds: f64) {
        let Some(player) = current_player() else {
            return;
        };
        let duration = player.get_f64("duration").unwrap_or(0.0);
        let target = if duration > 0.0 {
            seconds.clamp(0.0, duration)
        } else {
            seconds.max(0.0)
        };
        let value = format!("{target:.3}");
        let _ = player.command(&["seek", &value, "absolute+exact"]);
    }

    pub fn seek_by(delta: f64) -> f64 {
        let position = state().map(|state| state.position).unwrap_or(0.0);
        let target = (position + delta).max(0.0);
        seek(target);
        target
    }

    pub fn state() -> Option<PlaybackState> {
        let (player, pip, has_file) = {
            let guard = lock_host();
            let host = guard.as_ref()?;
            (host.player.clone()?, host.pip, host.path.is_some())
        };
        if !has_file {
            return None;
        }
        let position = player.get_f64("time-pos").unwrap_or(0.0);
        let duration = player.get_f64("duration").unwrap_or(0.0);
        let paused = player.get_bool("pause").unwrap_or(true);
        let ended = player.get_bool("eof-reached").unwrap_or(false);
        Some(PlaybackState {
            playing: !paused && !ended,
            position,
            duration,
            ended,
            pip,
        })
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
    pub fn set_hdr(_mode: &str, _tone_mapping: &str) {}
    pub fn apply_subtitles(_enabled: bool, _size: u32, _delay_ms: i32) {}
    pub fn add_subtitle(_path: &Path) -> Result<(), String> {
        Err("Media playback is Windows-only".to_string())
    }
    pub fn show_menu(_kind: Option<&str>) {}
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
