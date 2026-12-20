//! Asking Windows for administrator rights, only when a feature needs them.
//!
//! The app itself runs unprivileged. The disk analyzer offers a restart with
//! elevation because reading a raw NTFS volume needs it.

/// Relaunch this executable elevated with the given arguments. Shows the UAC
/// prompt. Returns false when the user declines or the shell call fails.
#[cfg(windows)]
pub fn relaunch_elevated(args: &[&str]) -> bool {
    use windows::core::HSTRING;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(exe) = exe.to_str() else {
        return false;
    };
    let verb = HSTRING::from("runas");
    let file = HSTRING::from(exe);
    let parameters = HSTRING::from(args.join(" "));
    // ShellExecuteW returns a value above 32 on success.
    let result = unsafe {
        ShellExecuteW(
            None,
            &verb,
            &file,
            &parameters,
            None,
            SW_SHOWNORMAL,
        )
    };
    result.0 as usize > 32
}

#[cfg(not(windows))]
pub fn relaunch_elevated(_args: &[&str]) -> bool {
    false
}

/// Quote command-line arguments so Windows passes each one through intact.
#[cfg(windows)]
fn quote_args(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if arg.contains(' ') {
                format!("\"{arg}\"")
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Run another program elevated, showing the UAC prompt, and wait for it to
/// finish. Returns false when the user declines or the shell call fails.
#[cfg(windows)]
pub fn run_elevated(program: &str, args: &[String]) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{INFINITE, WaitForSingleObject};
    use windows::Win32::UI::Shell::{
        SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::HSTRING;

    let parameters = quote_args(args);
    let verb = HSTRING::from("runas");
    let file = HSTRING::from(program);
    let parameters = HSTRING::from(parameters);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: windows::core::PCWSTR::from_raw(verb.as_ptr()),
        lpFile: windows::core::PCWSTR::from_raw(file.as_ptr()),
        lpParameters: windows::core::PCWSTR::from_raw(parameters.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    if unsafe { ShellExecuteExW(&mut info) }.is_err() {
        return false;
    }
    // Wait for the uninstaller to finish before reviewing leftovers.
    if !info.hProcess.is_invalid() {
        unsafe {
            WaitForSingleObject(info.hProcess, INFINITE);
            let _ = CloseHandle(info.hProcess);
        }
    }
    true
}

#[cfg(not(windows))]
pub fn run_elevated(_program: &str, _args: &[String]) -> bool {
    false
}

/// Start another program elevated without waiting for it to finish. Used to
/// hand the setup exe the job of replacing this app; the caller quits next.
#[cfg(windows)]
pub fn run_elevated_detached(program: &str, args: &[String]) -> bool {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::HSTRING;

    let verb = HSTRING::from("runas");
    let file = HSTRING::from(program);
    let parameters = HSTRING::from(quote_args(args));
    // ShellExecuteW returns a value above 32 on success.
    let result = unsafe {
        ShellExecuteW(None, &verb, &file, &parameters, None, SW_SHOWNORMAL)
    };
    result.0 as usize > 32
}

#[cfg(not(windows))]
pub fn run_elevated_detached(_program: &str, _args: &[String]) -> bool {
    false
}

/// The single-instance mutex, kept so an elevated relaunch can hand it over
/// without waiting for this process to exit.
#[cfg(windows)]
static INSTANCE_HANDLE: std::sync::Mutex<isize> = std::sync::Mutex::new(0);

/// Keep one app instance per desktop session. The elevated handoff passes
/// `replace = true`: the old window releases the slot as it exits, so the new
/// elevated process waits briefly for it. Returns false when another instance
/// still owns the slot.
#[cfg(windows)]
pub fn claim_single_instance(replace: bool) -> bool {
    use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::core::HSTRING;

    let name = HSTRING::from("Local\\DiskFileExplorer.SingleInstance");
    let attempts = if replace { 20 } else { 1 };
    for attempt in 0..attempts {
        match unsafe { CreateMutexW(None, true, &name) } {
            Ok(handle) => {
                let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
                if !exists {
                    if let Ok(mut slot) = INSTANCE_HANDLE.lock() {
                        *slot = handle.0 as isize;
                    }
                    return true;
                }
                unsafe {
                    let _ = CloseHandle(handle);
                }
            }
            // Without a guard the app still runs instead of refusing to open.
            Err(_) => return true,
        }
        if attempt + 1 < attempts {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    false
}

/// Give the single-instance slot up right before an elevated relaunch, so the
/// new process does not have to wait for this one to exit.
#[cfg(windows)]
pub fn release_single_instance() {
    use windows::Win32::Foundation::{HANDLE, CloseHandle};
    let Ok(mut slot) = INSTANCE_HANDLE.lock() else {
        return;
    };
    if *slot != 0 {
        unsafe {
            let _ = CloseHandle(HANDLE(*slot as *mut _));
        }
        *slot = 0;
    }
}

#[cfg(not(windows))]
pub fn release_single_instance() {}

#[cfg(not(windows))]
pub fn claim_single_instance(_replace: bool) -> bool {
    true
}

/// Bring the window of the already-running instance to the front.
#[cfg(windows)]
pub fn focus_existing_window() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SW_RESTORE, SetForegroundWindow, ShowWindow,
    };
    use windows::core::HSTRING;

    let title = HSTRING::from("Disk File Explorer");
    let Ok(window) = (unsafe { FindWindowW(None, &title) }) else {
        return false;
    };
    unsafe {
        let _ = ShowWindow(window, SW_RESTORE);
        let _ = SetForegroundWindow(window);
    }
    true
}

#[cfg(not(windows))]
pub fn focus_existing_window() -> bool {
    false
}

/// True when this process already runs with administrator rights.
#[cfg(windows)]
pub fn is_elevated() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = 0u32;
        let read = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(token);
        read && elevation.TokenIsElevated != 0
    }
}

#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    false
}
