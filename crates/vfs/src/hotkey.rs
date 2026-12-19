//! A system-wide hotkey (Alt+Space) that asks quick search to open.
//!
//! The key is registered on its own thread with a message loop, because the
//! window procedure belongs to the UI framework. The app polls the flag; the
//! listener also brings the existing window to the front.

use std::sync::atomic::{AtomicBool, Ordering};

/// Set when the hotkey fires; the UI takes it with [`take_pressed`].
static PRESSED: AtomicBool = AtomicBool::new(false);

/// True once, right after Alt+Space fired.
pub fn take_pressed() -> bool {
    PRESSED.swap(false, Ordering::Relaxed)
}

/// Register the hotkey. Returns false when the OS refused it (another app
/// already owns the key) or on a platform without it.
#[cfg(windows)]
pub fn spawn_quick_search_hotkey() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_NOREPEAT, RegisterHotKey};
    use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};

    const HOTKEY_ID: i32 = 0x4446; // "DF"
    const VK_SPACE: u32 = 0x20;

    let (sender, receiver) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("dfe-hotkey".to_string())
        .spawn(move || {
            let registered =
                unsafe { RegisterHotKey(None, HOTKEY_ID, MOD_ALT | MOD_NOREPEAT, VK_SPACE) };
            let ok = registered.is_ok();
            let _ = sender.send(ok);
            if !ok {
                return;
            }
            let mut message = MSG::default();
            while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
                if message.message == WM_HOTKEY {
                    crate::elevate::focus_existing_window();
                    PRESSED.store(true, Ordering::Relaxed);
                }
            }
        })
        .is_ok();
    if !spawned {
        return false;
    }
    receiver
        .recv_timeout(std::time::Duration::from_secs(2))
        .unwrap_or(false)
}

#[cfg(not(windows))]
pub fn spawn_quick_search_hotkey() -> bool {
    false
}
