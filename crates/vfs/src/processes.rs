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

const BROWSERS: [(&str, &str); 4] = [
    ("Chrome", "chrome.exe"),
    ("Edge", "msedge.exe"),
    ("Brave", "brave.exe"),
    ("Firefox", "firefox.exe"),
];

/// Display names of the browsers that are currently running.
pub fn running_browsers() -> Vec<&'static str> {
    let processes = running_processes();
    BROWSERS
        .iter()
        .filter(|(_, exe)| processes.iter().any(|process| process == exe))
        .map(|(label, _)| *label)
        .collect()
}

/// The browser a junk location belongs to, if any.
pub fn junk_browser(id: &str) -> Option<&'static str> {
    match id {
        "browser-chrome" | "trace-chrome-history" => Some("Chrome"),
        "browser-edge" | "trace-edge-history" => Some("Edge"),
        "browser-brave" | "trace-brave-history" => Some("Brave"),
        "browser-firefox" => Some("Firefox"),
        _ => None,
    }
}
