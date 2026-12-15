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

    let parameters = args
        .iter()
        .map(|arg| {
            if arg.contains(' ') {
                format!("\"{arg}\"")
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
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
