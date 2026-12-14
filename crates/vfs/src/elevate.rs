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
