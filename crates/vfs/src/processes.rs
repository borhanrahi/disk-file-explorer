//! Which programs are running, so we never pull the rug out from under them.

/// Lower-case executable names of every running process.
#[cfg(windows)]
pub fn running_processes() -> Vec<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };

    let mut out = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let end = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                out.push(String::from_utf16_lossy(&entry.szExeFile[..end]).to_lowercase());
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }
    out
}

#[cfg(not(windows))]
pub fn running_processes() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(read_dir) = std::fs::read_dir("/proc") {
        for entry in read_dir.flatten() {
            if let Ok(comm) = std::fs::read_to_string(entry.path().join("comm")) {
                out.push(comm.trim().to_lowercase());
            }
        }
    }
    out
}

/// Lower-case full executable paths of every running process this process can
/// open (protected processes are simply missing). Used to tell whether an
/// installed app is running from its own folder.
#[cfg(windows)]
pub fn running_process_paths() -> Vec<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::core::PWSTR;

    let mut out = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                if let Ok(process) = OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    entry.th32ProcessID,
                ) {
                    let mut buffer = [0u16; 1024];
                    let mut length = buffer.len() as u32;
                    if QueryFullProcessImageNameW(
                        process,
                        PROCESS_NAME_WIN32,
                        PWSTR(buffer.as_mut_ptr()),
                        &mut length,
                    )
                    .is_ok()
                    {
                        out.push(
                            String::from_utf16_lossy(&buffer[..length as usize]).to_lowercase(),
                        );
                    }
                    let _ = CloseHandle(process);
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }
    out
}

#[cfg(not(windows))]
pub fn running_process_paths() -> Vec<String> {
    Vec::new()
}

/// Whether a process runs from inside `install_location`.
pub fn app_is_running(install_location: &str, process_paths: &[String]) -> bool {
    let folder = install_location
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase();
    if folder.is_empty() {
        return false;
    }
    process_paths.iter().any(|process| {
        process
            .strip_prefix(&folder)
            .map(|rest| rest.starts_with('\\'))
            .unwrap_or(false)
    })
}

const APPS: [(&str, &str); 8] = [
    ("Chrome", "chrome.exe"),
    ("Edge", "msedge.exe"),
    ("Brave", "brave.exe"),
    ("Firefox", "firefox.exe"),
    ("VS Code", "code.exe"),
    ("Discord", "discord.exe"),
    ("Slack", "slack.exe"),
    ("Teams", "teams.exe"),
];

/// Display names of the tracked apps that are currently running.
pub fn running_apps() -> Vec<&'static str> {
    let processes = running_processes();
    let mut apps: Vec<&'static str> = APPS
        .iter()
        .filter(|(_, exe)| processes.iter().any(|process| process == exe))
        .map(|(label, _)| *label)
        .collect();
    apps.sort_unstable();
    apps.dedup();
    apps
}

/// The app a junk location belongs to, if any.
pub fn junk_app(id: &str) -> Option<&'static str> {
    match id {
        "browser-chrome" | "trace-chrome-history" => Some("Chrome"),
        "browser-edge" | "trace-edge-history" => Some("Edge"),
        "browser-brave" | "trace-brave-history" => Some("Brave"),
        "browser-firefox" => Some("Firefox"),
        "discord-cache" => Some("Discord"),
        "slack-cache" => Some("Slack"),
        "teams-cache" => Some("Teams"),
        id if id.starts_with("vscode-") => Some("VS Code"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::app_is_running;

    #[test]
    fn a_process_under_the_install_folder_counts() {
        let processes = vec![
            r"c:\program files\discord\discord.exe".to_string(),
            r"c:\windows\explorer.exe".to_string(),
        ];
        assert!(app_is_running(r"C:\Program Files\Discord", &processes));
        assert!(app_is_running(r"C:/Program Files/Discord/", &processes));
        // A sibling whose name merely starts the same does not.
        assert!(!app_is_running(r"C:\Program Files\Disc", &processes));
        assert!(!app_is_running("", &processes));
    }
}
