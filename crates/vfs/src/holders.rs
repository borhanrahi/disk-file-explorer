//! Which processes hold files open, via the Windows Restart Manager.
//!
//! Used by the uninstaller to explain why a leftover could not be deleted.

/// Application names holding any of `paths` open. Empty when unknown.
#[cfg(windows)]
pub fn file_holders(paths: &[String]) -> Vec<String> {
    use windows::Win32::System::RestartManager::{
        CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
        RmStartSession,
    };
    use windows::core::{PCWSTR, PWSTR};

    if paths.is_empty() {
        return Vec::new();
    }
    let wide: Vec<Vec<u16>> = paths
        .iter()
        .map(|path| path.encode_utf16().chain(std::iter::once(0)).collect())
        .collect();
    let pointers: Vec<PCWSTR> = wide
        .iter()
        .map(|value| PCWSTR::from_raw(value.as_ptr()))
        .collect();

    let mut session = 0u32;
    let mut key = vec![0u16; CCH_RM_SESSION_KEY as usize + 1];
    let mut names: Vec<String> = Vec::new();
    unsafe {
        if RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr())).0 != 0 {
            return names;
        }
        if RmRegisterResources(session, Some(&pointers), None, None).0 == 0 {
            let mut needed = 0u32;
            let mut count = 0u32;
            let mut reasons = 0u32;
            let _ = RmGetList(session, &mut needed, &mut count, None, &mut reasons);
            if needed > 0 {
                let mut info = vec![RM_PROCESS_INFO::default(); needed as usize];
                count = needed;
                if RmGetList(
                    session,
                    &mut needed,
                    &mut count,
                    Some(info.as_mut_ptr()),
                    &mut reasons,
                )
                .0 == 0
                {
                    for process in info.iter().take(count as usize) {
                        let end = process
                            .strAppName
                            .iter()
                            .position(|unit| *unit == 0)
                            .unwrap_or(process.strAppName.len());
                        let name = String::from_utf16_lossy(&process.strAppName[..end]);
                        if !name.is_empty() && !names.contains(&name) {
                            names.push(name);
                        }
                    }
                }
            }
        }
        let _ = RmEndSession(session);
    }
    names
}

#[cfg(not(windows))]
pub fn file_holders(_paths: &[String]) -> Vec<String> {
    Vec::new()
}
