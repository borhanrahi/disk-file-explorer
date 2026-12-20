//! The notification-area icon and its balloon notifications.
//!
//! The app has no full tray host yet (start with Windows and background
//! residency are a later slice). This module provides the small piece the
//! low-disk warning needs: one hidden window on its own message-loop thread
//! owning a tray icon, which Windows shows notifications from and which
//! brings the app window back on a click. All callers just send a message to
//! that thread, so the UI never blocks on the shell.

#[cfg(windows)]
mod imp {
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;

    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Shell::{
        NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
        NIN_BALLOONUSERCLICK, NIN_SELECT, NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, IDI_APPLICATION,
        LoadIconW, MSG, PM_REMOVE, PeekMessageW, RegisterClassW, TranslateMessage, WINDOW_EX_STYLE,
        WINDOW_STYLE, WM_APP, WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WNDCLASSW, WNDPROC,
    };
    use windows::core::PCWSTR;

    const TRAY_UID: u32 = 1;
    const CALLBACK_MESSAGE: u32 = WM_APP + 0x44;

    enum Command {
        Notify {
            title: String,
            body: String,
            reply: Sender<bool>,
        },
    }

    static SENDER: OnceLock<Mutex<Option<Sender<Command>>>> = OnceLock::new();

    fn sender_slot() -> &'static Mutex<Option<Sender<Command>>> {
        SENDER.get_or_init(|| Mutex::new(None))
    }

    /// Start the tray icon thread once. Returns false when it could not start.
    fn start() -> bool {
        let slot = sender_slot();
        let mut guard = slot.lock().unwrap_or_else(|error| error.into_inner());
        if guard.is_some() {
            return true;
        }
        let (sender, receiver) = mpsc::channel();
        let (ready_sender, ready_receiver) = mpsc::channel::<bool>();
        let spawned = std::thread::Builder::new()
            .name("dfe-tray".to_string())
            .spawn(move || {
                run_tray(receiver, ready_sender);
            })
            .is_ok();
        if !spawned {
            return false;
        }
        if ready_receiver
            .recv_timeout(Duration::from_secs(3))
            .unwrap_or(false)
        {
            *guard = Some(sender);
            true
        } else {
            false
        }
    }

    /// Show a native tray balloon. Returns false when it could not be shown,
    /// so the caller does not count that day as told.
    pub fn notify(title: &str, body: &str) -> bool {
        if !start() {
            return false;
        }
        let sender = {
            let guard = sender_slot()
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            guard.clone()
        };
        let Some(sender) = sender else {
            return false;
        };
        let (reply_sender, reply_receiver) = mpsc::channel();
        if sender
            .send(Command::Notify {
                title: title.to_string(),
                body: body.to_string(),
                reply: reply_sender,
            })
            .is_err()
        {
            return false;
        }
        reply_receiver
            .recv_timeout(Duration::from_secs(2))
            .unwrap_or(false)
    }

    fn copy_text(buffer: &mut [u16], text: &str) {
        buffer.fill(0);
        let limit = buffer.len().saturating_sub(1);
        for (index, unit) in text.encode_utf16().take(limit).enumerate() {
            buffer[index] = unit;
        }
    }

    unsafe fn show_balloon(hwnd: HWND, title: &str, body: &str) -> bool {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_UID,
            uFlags: NIF_INFO,
            dwInfoFlags: NIIF_INFO,
            ..Default::default()
        };
        copy_text(&mut data.szInfoTitle, title);
        copy_text(&mut data.szInfo, body);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) }.as_bool()
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == CALLBACK_MESSAGE {
            let code = (lparam.0 as u32) & 0xFFFF;
            if code == NIN_BALLOONUSERCLICK
                || code == NIN_SELECT
                || code == WM_LBUTTONUP
                || code == WM_LBUTTONDBLCLK
            {
                dfe_vfs::focus_existing_window();
            }
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    fn run_tray(receiver: Receiver<Command>, ready: Sender<bool>) -> bool {
        let hinstance = match unsafe { GetModuleHandleW(None) } {
            Ok(module) => HINSTANCE(module.0),
            Err(_) => {
                let _ = ready.send(false);
                return false;
            }
        };
        let class_name: Vec<u16> = "DiskFileExplorerTrayWindow\0".encode_utf16().collect();
        let window_title: Vec<u16> = "Disk File Explorer\0".encode_utf16().collect();
        let window_proc: WNDPROC = Some(wnd_proc);
        let class = WNDCLASSW {
            lpfnWndProc: window_proc,
            hInstance: hinstance,
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        unsafe {
            RegisterClassW(&class);
        }
        let hwnd = match unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_name.as_ptr()),
                PCWSTR(window_title.as_ptr()),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinstance),
                None,
            )
        } {
            Ok(hwnd) => hwnd,
            Err(_) => {
                let _ = ready.send(false);
                return false;
            }
        };

        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_UID,
            uFlags: NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: CALLBACK_MESSAGE,
            ..Default::default()
        };
        if let Ok(icon) = unsafe { LoadIconW(None, IDI_APPLICATION) } {
            data.hIcon = icon;
            data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        }
        copy_text(&mut data.szTip, "Disk File Explorer");
        if !unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool() {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            let _ = ready.send(false);
            return false;
        }
        let _ = ready.send(true);

        let mut message = MSG::default();
        loop {
            loop {
                let has_message =
                    unsafe { PeekMessageW(&mut message, Some(hwnd), 0, 0, PM_REMOVE) }.as_bool();
                if !has_message {
                    break;
                }
                if message.message == WM_DESTROY {
                    unsafe {
                        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
                        let _ = DestroyWindow(hwnd);
                    }
                    return false;
                }
                unsafe {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            match receiver.recv_timeout(Duration::from_millis(100)) {
                Ok(Command::Notify { title, body, reply }) => {
                    let shown = unsafe { show_balloon(hwnd, &title, &body) };
                    let _ = reply.send(shown);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    unsafe {
                        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
                        let _ = DestroyWindow(hwnd);
                    }
                    return false;
                }
            }
        }
    }
}

#[cfg(windows)]
pub use imp::notify;

#[cfg(not(windows))]
pub fn notify(_title: &str, _body: &str) -> bool {
    false
}
