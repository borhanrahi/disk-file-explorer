//! "Install with monitoring": record what an installer changes so a later
//! uninstall knows exactly what it added.
//!
//! The work is done in Rust: bounded directory walks, registry reads through
//! `winreg`, scheduled task files, and a direct installer launch (with a
//! Win32 `ShellExecuteExW` elevation fallback when the executable asks for
//! administrator rights).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use crate::install_trace_file::{
    InstallTrace, TraceFileEntry, TraceProgram, TraceRegistryEntry, TraceService, TraceTask,
    new_trace_id, now_ms, save_trace,
};

/// An installer that ran this long and exited cleanly has done its work.
pub const MIN_AUTO_FINISH_MS: u64 = 20_000;
/// How long to let the machine settle after the installer closes.
const SETTLE_MS: u64 = 3_000;
/// A monitor nobody finished is abandoned and its snapshot freed.
const SESSION_TTL_MS: u64 = 3 * 60 * 60 * 1000;

const CAPTURE_MAX_ENTRIES: usize = 400_000;
const WALK_BUDGET_MS: u64 = 90_000;
const MAX_ADDED: usize = 5_000;
const MAX_NEW_DEPTH: usize = 3;

/// Folders that change on their own while an installer runs and that no
/// program's leftovers live in. Matched by exact name below a root.
const CHURN: [&str; 19] = [
    "temp",
    "tmp",
    "microsoft",
    "packages",
    "crashdumps",
    "d3dscache",
    "cache",
    "caches",
    "code cache",
    "gpucache",
    "inetcache",
    "history",
    "windowsapps",
    "windows nt",
    "$recycle.bin",
    "system volume information",
    "installer",
    "package cache",
    "logs",
];

/* --------------------------------------------------------------- snapshot */

#[derive(Clone, Debug)]
struct FileSnapshot {
    map: HashMap<String, String>,
    truncated: bool,
}

#[derive(Clone, Debug, Default)]
struct FileDiff {
    added: Vec<TraceFileEntry>,
    modified: u64,
    added_truncated: bool,
    truncated: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct UninstallEntry {
    key: String,
    ps_key: String,
    name: String,
    publisher: String,
    version: String,
    install_location: String,
    uninstall_string: String,
    estimated_size: u64,
    system_component: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct RunEntry {
    key: String,
    value_name: String,
    data: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ServiceEntry {
    name: String,
    path_name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct TaskEntry {
    name: String,
    path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct SystemState {
    uninstall: Vec<UninstallEntry>,
    run: Vec<RunEntry>,
    services: Vec<ServiceEntry>,
    tasks: Vec<TaskEntry>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct StateDiff {
    uninstall: Vec<UninstallEntry>,
    run: Vec<RunEntry>,
    services: Vec<ServiceEntry>,
    tasks: Vec<TaskEntry>,
}

/// The folders an installer usually writes to, with the walk depth.
fn monitor_file_roots() -> Vec<(PathBuf, usize)> {
    let mut roots: Vec<(PathBuf, usize)> = Vec::new();
    let mut add = |path: PathBuf| {
        if !path.as_os_str().is_empty() {
            roots.push((path, 4));
        }
    };
    for variable in [
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
        "LOCALAPPDATA",
        "APPDATA",
    ] {
        if let Ok(value) = std::env::var(variable) {
            if !value.is_empty() {
                add(PathBuf::from(value));
            }
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.is_empty() {
            add(PathBuf::from(appdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu"));
        }
    }
    if let Ok(programdata) = std::env::var("ProgramData") {
        if !programdata.is_empty() {
            add(PathBuf::from(programdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu"));
        }
    }
    let mut seen = HashSet::new();
    roots.retain(|(path, _)| seen.insert(path.to_string_lossy().to_lowercase()));
    roots
}

struct WalkItem {
    path: PathBuf,
    path_key: String,
    is_directory: bool,
    depth: usize,
    size_bytes: u64,
    signature: String,
}

struct WalkState {
    visited: usize,
    truncated: bool,
}

fn walk_roots(
    roots: &[(PathBuf, usize)],
    max_entries: usize,
    budget_ms: u64,
    state: &mut WalkState,
    mut visit: impl FnMut(&WalkItem) -> bool,
) {
    let started = Instant::now();
    for (root_path, root_depth) in roots {
        let mut level: Vec<(PathBuf, usize)> = vec![(root_path.clone(), 0)];
        while !level.is_empty() {
            let mut next = Vec::new();
            for (dir, depth) in level {
                if state.visited >= max_entries || started.elapsed().as_millis() as u64 > budget_ms
                {
                    state.truncated = true;
                    return;
                }
                let Ok(entries) = std::fs::read_dir(&dir) else {
                    continue;
                };
                let mut stats = Vec::new();
                for entry in entries.flatten() {
                    let Ok(file_type) = entry.file_type() else {
                        continue;
                    };
                    if file_type.is_symlink() {
                        continue;
                    }
                    let is_directory = file_type.is_dir();
                    if !is_directory && !file_type.is_file() {
                        continue;
                    }
                    let name = entry.file_name();
                    let lower_name = name.to_string_lossy().to_lowercase();
                    if is_directory && CHURN.contains(&lower_name.as_str()) {
                        continue;
                    }
                    let full = entry.path();
                    let (size_bytes, signature) = if is_directory {
                        (0, "d".to_string())
                    } else {
                        let Ok(metadata) = std::fs::symlink_metadata(&full) else {
                            continue;
                        };
                        let size = metadata.len();
                        let mtime_ms = metadata
                            .modified()
                            .ok()
                            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                            .map(|duration| {
                                (duration.as_nanos() as f64 / 1_000_000.0).round() as i64
                            })
                            .unwrap_or(0);
                        (size, format!("{size}|{mtime_ms}"))
                    };
                    stats.push(WalkItem {
                        path: full,
                        path_key: String::new(),
                        is_directory,
                        depth: depth + 1,
                        size_bytes,
                        signature,
                    });
                }
                stats.sort_by(|a, b| {
                    a.path
                        .to_string_lossy()
                        .to_lowercase()
                        .cmp(&b.path.to_string_lossy().to_lowercase())
                });
                for mut item in stats {
                    item.path_key = item.path.to_string_lossy().to_lowercase();
                    let full = item.path.clone();
                    let is_directory = item.is_directory;
                    let item_depth = item.depth;
                    state.visited += 1;
                    let skip_children = visit(&item);
                    if is_directory && !skip_children && item_depth < *root_depth {
                        next.push((full, item_depth));
                    }
                }
            }
            level = next;
        }
    }
}

fn capture_files_with(
    roots: &[(PathBuf, usize)],
    max_entries: usize,
    budget_ms: u64,
) -> FileSnapshot {
    let mut map = HashMap::new();
    let mut state = WalkState {
        visited: 0,
        truncated: false,
    };
    walk_roots(roots, max_entries, budget_ms, &mut state, |item| {
        map.insert(item.path_key.clone(), item.signature.clone());
        false
    });
    FileSnapshot {
        map,
        truncated: state.truncated,
    }
}

fn capture_files() -> FileSnapshot {
    capture_files_with(&monitor_file_roots(), CAPTURE_MAX_ENTRIES, WALK_BUDGET_MS)
}

fn diff_files_with(
    before: &FileSnapshot,
    roots: &[(PathBuf, usize)],
    max_entries: usize,
    budget_ms: u64,
) -> FileDiff {
    let mut added = Vec::new();
    let mut modified = 0u64;
    let mut added_truncated = false;
    let mut state = WalkState {
        visited: 0,
        truncated: false,
    };
    walk_roots(roots, max_entries, budget_ms, &mut state, |item| {
        let known = before.map.get(&item.path_key);
        let mut skip_children = false;
        match known {
            None => {
                skip_children = item.is_directory;
                if item.depth <= MAX_NEW_DEPTH {
                    if added.len() >= MAX_ADDED {
                        added_truncated = true;
                    } else {
                        added.push(TraceFileEntry {
                            path: item.path.to_string_lossy().to_string(),
                            is_directory: item.is_directory,
                            size_bytes: if item.is_directory {
                                None
                            } else {
                                Some(item.size_bytes)
                            },
                        });
                    }
                }
            }
            Some(signature) if !item.is_directory && signature != &item.signature => {
                modified += 1;
            }
            _ => {}
        }
        skip_children
    });
    for entry in &mut added {
        if entry.is_directory {
            entry.size_bytes = Some(crate::cleanup::dir_size(Path::new(&entry.path)));
        }
    }
    FileDiff {
        added,
        modified,
        added_truncated,
        truncated: state.truncated || before.truncated,
    }
}

fn diff_files(before: &FileSnapshot) -> FileDiff {
    diff_files_with(
        before,
        &monitor_file_roots(),
        CAPTURE_MAX_ENTRIES,
        WALK_BUDGET_MS,
    )
}

/* ----------------------------------------------------------- system state */

#[cfg(windows)]
mod registry_snapshot {
    use std::path::{Path, PathBuf};

    use super::{RunEntry, ServiceEntry, SystemState, TaskEntry, UninstallEntry};
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};

    fn text(key: &RegKey, name: &str) -> String {
        key.get_value::<String, _>(name).unwrap_or_default()
    }

    fn number(key: &RegKey, name: &str) -> u64 {
        if let Ok(value) = key.get_value::<u32, _>(name) {
            return u64::from(value);
        }
        if let Ok(value) = key.get_value::<u64, _>(name) {
            return value;
        }
        if let Ok(value) = key.get_value::<String, _>(name) {
            return value.trim().parse().unwrap_or(0);
        }
        0
    }

    pub fn capture_system_state() -> Result<SystemState, String> {
        let mut state = SystemState::default();

        let uninstall_roots: [(RegKey, &str, &str, &str); 3] = [
            (
                RegKey::predef(HKEY_LOCAL_MACHINE),
                "HKEY_LOCAL_MACHINE",
                "HKLM",
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            ),
            (
                RegKey::predef(HKEY_LOCAL_MACHINE),
                "HKEY_LOCAL_MACHINE",
                "HKLM",
                r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
            ),
            (
                RegKey::predef(HKEY_CURRENT_USER),
                "HKEY_CURRENT_USER",
                "HKCU",
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            ),
        ];
        for (root, hive, ps_hive, subkey) in uninstall_roots {
            let Ok(root_key) = root.open_subkey_with_flags(subkey, KEY_READ) else {
                continue;
            };
            for child in root_key.enum_keys().flatten() {
                let Ok(key) = root_key.open_subkey_with_flags(&child, KEY_READ) else {
                    continue;
                };
                let name = text(&key, "DisplayName");
                if name.is_empty() {
                    continue;
                }
                state.uninstall.push(UninstallEntry {
                    key: format!("{hive}\\{subkey}\\{child}"),
                    ps_key: format!("{ps_hive}:\\{subkey}\\{child}"),
                    name,
                    publisher: text(&key, "Publisher"),
                    version: text(&key, "DisplayVersion"),
                    install_location: text(&key, "InstallLocation"),
                    uninstall_string: text(&key, "UninstallString"),
                    estimated_size: number(&key, "EstimatedSize"),
                    system_component: number(&key, "SystemComponent") == 1,
                });
            }
        }

        let run_roots: [(RegKey, &str, &str); 5] = [
            (
                RegKey::predef(HKEY_CURRENT_USER),
                "HKEY_CURRENT_USER",
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
            ),
            (
                RegKey::predef(HKEY_CURRENT_USER),
                "HKEY_CURRENT_USER",
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\RunOnce",
            ),
            (
                RegKey::predef(HKEY_LOCAL_MACHINE),
                "HKEY_LOCAL_MACHINE",
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
            ),
            (
                RegKey::predef(HKEY_LOCAL_MACHINE),
                "HKEY_LOCAL_MACHINE",
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\RunOnce",
            ),
            (
                RegKey::predef(HKEY_LOCAL_MACHINE),
                "HKEY_LOCAL_MACHINE",
                r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run",
            ),
        ];
        for (root, hive, subkey) in run_roots {
            let Ok(key) = root.open_subkey_with_flags(subkey, KEY_READ) else {
                continue;
            };
            for value_name in key.enum_values().flatten().map(|(name, _)| name) {
                let data = text(&key, &value_name);
                state.run.push(RunEntry {
                    key: format!("{hive}\\{subkey}"),
                    value_name,
                    data,
                });
            }
        }

        if let Ok(services_root) = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(r"SYSTEM\CurrentControlSet\Services", KEY_READ)
        {
            for name in services_root.enum_keys().flatten() {
                let Ok(key) = services_root.open_subkey_with_flags(&name, KEY_READ) else {
                    continue;
                };
                state.services.push(ServiceEntry {
                    path_name: text(&key, "ImagePath"),
                    name,
                });
            }
        }

        state.tasks = capture_tasks();
        Ok(state)
    }

    fn walk_tasks(dir: &Path, task_path: &str, depth: usize, out: &mut Vec<TaskEntry>) {
        if depth > 32 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if file_type.is_dir() {
                let next = format!("{task_path}{name}\\");
                walk_tasks(&entry.path(), &next, depth + 1, out);
            } else if file_type.is_file() {
                out.push(TaskEntry {
                    name,
                    path: task_path.to_string(),
                });
            }
        }
    }

    fn capture_tasks() -> Vec<TaskEntry> {
        let windows = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
        let root = PathBuf::from(windows).join("System32").join("Tasks");
        let mut tasks = Vec::new();
        walk_tasks(&root, "\\", 0, &mut tasks);
        tasks.sort_by(|a, b| {
            (a.path.to_lowercase(), a.name.to_lowercase())
                .cmp(&(b.path.to_lowercase(), b.name.to_lowercase()))
        });
        tasks
    }
}

#[cfg(windows)]
fn capture_system_state() -> Result<SystemState, String> {
    registry_snapshot::capture_system_state()
}

#[cfg(not(windows))]
fn capture_system_state() -> Result<SystemState, String> {
    Ok(SystemState::default())
}

fn diff_state(before: &SystemState, after: &SystemState) -> StateDiff {
    let uninstall_known: HashSet<String> = before
        .uninstall
        .iter()
        .map(|entry| entry.key.to_lowercase())
        .collect();
    let run_known: HashSet<String> = before
        .run
        .iter()
        .map(|entry| {
            format!(
                "{}|{}|{}",
                entry.key.to_lowercase(),
                entry.value_name.to_lowercase(),
                entry.data.to_lowercase()
            )
        })
        .collect();
    let service_known: HashSet<String> = before
        .services
        .iter()
        .map(|entry| entry.name.to_lowercase())
        .collect();
    let task_known: HashSet<String> = before
        .tasks
        .iter()
        .map(|entry| format!("{}{}", entry.path.to_lowercase(), entry.name.to_lowercase()))
        .collect();
    StateDiff {
        uninstall: after
            .uninstall
            .iter()
            .filter(|entry| !uninstall_known.contains(&entry.key.to_lowercase()))
            .cloned()
            .collect(),
        run: after
            .run
            .iter()
            .filter(|entry| {
                !run_known.contains(&format!(
                    "{}|{}|{}",
                    entry.key.to_lowercase(),
                    entry.value_name.to_lowercase(),
                    entry.data.to_lowercase()
                ))
            })
            .cloned()
            .collect(),
        services: after
            .services
            .iter()
            .filter(|entry| !service_known.contains(&entry.name.to_lowercase()))
            .cloned()
            .collect(),
        tasks: after
            .tasks
            .iter()
            .filter(|entry| {
                !task_known.contains(&format!(
                    "{}{}",
                    entry.path.to_lowercase(),
                    entry.name.to_lowercase()
                ))
            })
            .cloned()
            .collect(),
    }
}

struct ChosenProgram {
    program: UninstallEntry,
    others: Vec<UninstallEntry>,
}

fn squash(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect()
}

fn choose_program(new_entries: &[UninstallEntry], installer_path: &str) -> Option<ChosenProgram> {
    let candidates: Vec<&UninstallEntry> = new_entries
        .iter()
        .filter(|entry| !entry.name.trim().is_empty() && !entry.system_component)
        .collect();
    if candidates.is_empty() {
        return None;
    }
    if candidates.len() == 1 {
        return Some(ChosenProgram {
            program: candidates[0].clone(),
            others: Vec::new(),
        });
    }
    let file_name = installer_path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(installer_path);
    let lower_name = file_name.to_lowercase();
    let stem = lower_name
        .strip_suffix(".msi")
        .or_else(|| lower_name.strip_suffix(".exe"))
        .unwrap_or(&lower_name);
    let installer_key = squash(stem);
    let prefix: String = installer_key.chars().take(6).collect();
    let resembles = |entry: &UninstallEntry| {
        let name = squash(&entry.name);
        let name_chars: Vec<char> = name.chars().collect();
        name_chars.len() >= 4
            && installer_key.chars().count() >= 4
            && (installer_key.contains(&name) || name.contains(prefix.as_str()))
    };
    let by_name: Vec<&UninstallEntry> = candidates
        .iter()
        .copied()
        .filter(|entry| resembles(entry))
        .collect();
    let pool: Vec<&UninstallEntry> = if by_name.is_empty() {
        candidates.clone()
    } else {
        by_name
    };
    let mut best: Option<&UninstallEntry> = None;
    for entry in &pool {
        let bigger = match best {
            None => true,
            Some(current) => entry.estimated_size > current.estimated_size,
        };
        if bigger {
            best = Some(entry);
        }
    }
    let best = best?;
    let chosen_key = best.key.clone();
    let others = candidates
        .iter()
        .filter(|entry| entry.key != chosen_key)
        .map(|entry| (*entry).clone())
        .collect();
    Some(ChosenProgram {
        program: best.clone(),
        others,
    })
}

fn is_windows_task_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower == "\\microsoft\\windows" || lower.starts_with("\\microsoft\\windows\\")
}

fn optional_text(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_string())
}

fn build_trace(
    id: String,
    installer_path: &str,
    created_at: u64,
    duration_ms: u64,
    state_diff: &StateDiff,
    file_diff: &FileDiff,
) -> InstallTrace {
    let chosen = choose_program(&state_diff.uninstall, installer_path);
    let program = chosen.as_ref().map(|chosen| TraceProgram {
        name: chosen.program.name.clone(),
        publisher: optional_text(&chosen.program.publisher),
        version: optional_text(&chosen.program.version),
        install_location: optional_text(&chosen.program.install_location),
        uninstall_string: optional_text(&chosen.program.uninstall_string),
        key: chosen.program.key.clone(),
        registry_key: optional_text(&chosen.program.ps_key),
    });
    let mut registry = Vec::new();
    if let Some(chosen) = &chosen {
        registry.push(TraceRegistryEntry {
            path: chosen.program.key.clone(),
            value_name: None,
        });
    }
    for entry in &state_diff.run {
        registry.push(TraceRegistryEntry {
            path: entry.key.clone(),
            value_name: Some(entry.value_name.clone()),
        });
    }
    InstallTrace {
        id,
        version: 1,
        created_at,
        duration_ms,
        installer: installer_path.to_string(),
        program,
        also_installed: chosen
            .map(|chosen| chosen.others.into_iter().map(|entry| entry.name).collect())
            .unwrap_or_default(),
        files: file_diff.added.clone(),
        modified_file_count: file_diff.modified,
        registry,
        services: state_diff
            .services
            .iter()
            .map(|service| TraceService {
                name: service.name.clone(),
                path_name: optional_text(&service.path_name),
            })
            .collect(),
        tasks: state_diff
            .tasks
            .iter()
            .filter(|task| !is_windows_task_path(&task.path))
            .map(|task| TraceTask {
                name: task.name.clone(),
                path: task.path.clone(),
            })
            .collect(),
        partial: file_diff.truncated || file_diff.added_truncated,
        imported_at: None,
    }
}

/* --------------------------------------------------------------- launching */

/// Why this cannot be run as an installer, or `None`.
pub fn validate_installer(path: &str) -> Option<&'static str> {
    if path.is_empty() || !Path::new(path).is_absolute() {
        return Some("Choose an installer by its full path.");
    }
    let extension = Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase);
    if !matches!(extension.as_deref(), Some("exe") | Some("msi")) {
        return Some("Only .exe and .msi installers can be monitored.");
    }
    match std::fs::metadata(path) {
        Err(_) => Some("That file does not exist."),
        Ok(metadata) if !metadata.is_file() => Some("That is not a file."),
        Ok(_) => None,
    }
}

struct LaunchResult {
    code: i32,
    error: Option<String>,
}

fn quote_arg(arg: &str) -> String {
    if arg.contains([' ', '\t', '"']) {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        arg.to_string()
    }
}

#[cfg(windows)]
fn launch_elevated_wait(program: &str, args: &[String]) -> Result<i32, String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
    use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::HSTRING;

    let parameters = args
        .iter()
        .map(|arg| quote_arg(arg))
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
        let error = windows::core::Error::from_thread();
        let message = error.message();
        return Err(if message.trim().is_empty() {
            error.to_string()
        } else {
            message
        });
    }
    let mut code: u32 = 1;
    if !info.hProcess.is_invalid() {
        unsafe {
            WaitForSingleObject(info.hProcess, INFINITE);
            let _ = GetExitCodeProcess(info.hProcess, &mut code);
            let _ = CloseHandle(info.hProcess);
        }
    }
    Ok(code as i32)
}

#[cfg(not(windows))]
fn launch_elevated_wait(_program: &str, _args: &[String]) -> Result<i32, String> {
    Err("Installer monitoring is Windows-only.".to_string())
}

fn run_program_wait(program: &str, args: &[String]) -> LaunchResult {
    match std::process::Command::new(program).args(args).spawn() {
        Ok(mut child) => match child.wait() {
            Ok(status) => LaunchResult {
                code: status.code().unwrap_or(1),
                error: None,
            },
            Err(error) => LaunchResult {
                code: 1,
                error: Some(error.to_string()),
            },
        },
        Err(error) if error.raw_os_error() == Some(740) => {
            match launch_elevated_wait(program, args) {
                Ok(code) => LaunchResult { code, error: None },
                Err(message) => LaunchResult {
                    code: 3,
                    error: Some(message),
                },
            }
        }
        Err(error) => LaunchResult {
            code: 1,
            error: Some(error.to_string()),
        },
    }
}

fn launch_installer_wait(installer_path: &str) -> LaunchResult {
    let path = Path::new(installer_path);
    let is_msi = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("msi"));
    if is_msi {
        run_program_wait(
            "msiexec.exe",
            &["/i".to_string(), installer_path.to_string()],
        )
    } else {
        run_program_wait(installer_path, &[])
    }
}

/* ----------------------------------------------------------- state machine */

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonitorState {
    Idle,
    Snapshotting,
    Installing,
    Exited,
    Analyzing,
    Done,
    Failed,
}

impl MonitorState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Snapshotting => "snapshotting",
            Self::Installing => "installing",
            Self::Exited => "exited",
            Self::Analyzing => "analyzing",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    pub fn is_running(self) -> bool {
        matches!(self, Self::Installing | Self::Exited | Self::Analyzing)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorTraceSummary {
    pub id: String,
    pub program_name: Option<String>,
    pub file_count: usize,
    pub registry_count: usize,
    pub task_count: usize,
    pub service_count: usize,
    pub partial: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorStatus {
    pub state: MonitorState,
    pub installer_path: Option<String>,
    pub started_at: Option<u64>,
    pub error: Option<String>,
    pub trace: Option<MonitorTraceSummary>,
}

impl MonitorStatus {
    fn idle() -> Self {
        Self {
            state: MonitorState::Idle,
            installer_path: None,
            started_at: None,
            error: None,
            trace: None,
        }
    }
}

struct Session {
    generation: u64,
    state: MonitorState,
    installer_path: String,
    started_at: u64,
    before_state: Option<SystemState>,
    before_files: Option<FileSnapshot>,
    error: Option<String>,
    trace: Option<MonitorTraceSummary>,
    expiry_at: Option<Instant>,
}

struct MonitorInner {
    generation: u64,
    session: Option<Session>,
}

impl MonitorInner {
    const fn new() -> Self {
        Self {
            generation: 0,
            session: None,
        }
    }

    fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.session = None;
    }

    fn expire_if_due(&mut self) {
        if self
            .session
            .as_ref()
            .and_then(|session| session.expiry_at)
            .is_some_and(|expiry| Instant::now() >= expiry)
        {
            self.clear();
        }
    }

    fn status(&self) -> MonitorStatus {
        let Some(session) = &self.session else {
            return MonitorStatus::idle();
        };
        MonitorStatus {
            state: session.state,
            installer_path: Some(session.installer_path.clone()),
            started_at: Some(session.started_at),
            error: session.error.clone(),
            trace: session.trace.clone(),
        }
    }
}

static MONITOR: OnceLock<Mutex<MonitorInner>> = OnceLock::new();

fn monitor() -> &'static Mutex<MonitorInner> {
    MONITOR.get_or_init(|| Mutex::new(MonitorInner::new()))
}

fn lock_monitor() -> std::sync::MutexGuard<'static, MonitorInner> {
    monitor()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn summary_of(trace: &InstallTrace) -> MonitorTraceSummary {
    MonitorTraceSummary {
        id: trace.id.clone(),
        program_name: trace.program.as_ref().map(|program| program.name.clone()),
        file_count: trace.files.len(),
        registry_count: trace.registry.len(),
        task_count: trace.tasks.len(),
        service_count: trace.services.len(),
        partial: trace.partial,
    }
}

/// The current monitor, or idle.
pub fn monitor_status() -> MonitorStatus {
    let mut inner = lock_monitor();
    inner.expire_if_due();
    inner.status()
}

/// Validate the installer, snapshot the machine, then run the installer in
/// the background. Blocks while the "before" snapshot is taken.
pub fn start_install_monitor(installer_path: &str) -> Result<MonitorStatus, String> {
    if let Some(problem) = validate_installer(installer_path) {
        return Err(problem.to_string());
    }
    let installer = installer_path.to_string();
    let mine = {
        let mut inner = lock_monitor();
        inner.expire_if_due();
        if inner.session.as_ref().is_some_and(|session| {
            session.state != MonitorState::Done && session.state != MonitorState::Failed
        }) {
            return Err("A monitored install is already in progress.".to_string());
        }
        inner.clear();
        let mine = inner.generation;
        inner.session = Some(Session {
            generation: mine,
            state: MonitorState::Snapshotting,
            installer_path: installer.clone(),
            started_at: now_ms(),
            before_state: None,
            before_files: None,
            error: None,
            trace: None,
            expiry_at: None,
        });
        mine
    };

    let captured = (|| -> Result<(SystemState, FileSnapshot), String> {
        let state = capture_system_state()?;
        let files = capture_files();
        Ok((state, files))
    })();
    let (before_state, before_files) = match captured {
        Ok(value) => value,
        Err(error) => {
            let mut inner = lock_monitor();
            if inner
                .session
                .as_ref()
                .is_some_and(|session| session.generation == mine)
            {
                inner.clear();
            }
            return Err(format!("The \"before\" snapshot failed: {error}"));
        }
    };

    let status = {
        let mut inner = lock_monitor();
        let ready = inner.session.as_ref().is_some_and(|session| {
            session.generation == mine && session.state == MonitorState::Snapshotting
        });
        if !ready {
            return Ok(inner.status());
        }
        if let Some(session) = inner.session.as_mut() {
            session.before_state = Some(before_state);
            session.before_files = Some(before_files);
            session.started_at = now_ms();
            session.state = MonitorState::Installing;
            session.expiry_at = Some(Instant::now() + Duration::from_millis(SESSION_TTL_MS));
        }
        inner.status()
    };

    spawn_installer_thread(installer, mine);
    Ok(status)
}

fn spawn_installer_thread(installer_path: String, mine: u64) {
    std::thread::spawn(move || {
        let result = launch_installer_wait(&installer_path);
        handle_installer_exit(mine, result);
    });
}

fn handle_installer_exit(mine: u64, result: LaunchResult) {
    let LaunchResult { code, error } = result;
    let auto_analyze = {
        let mut inner = lock_monitor();
        inner.expire_if_due();
        let Some(session) = inner.session.as_mut() else {
            return;
        };
        if session.generation != mine || session.state != MonitorState::Installing {
            return;
        }
        if let Some(error) = error {
            session.before_files = None;
            session.before_state = None;
            session.state = MonitorState::Failed;
            session.error = Some(error);
            None
        } else if code != 0 {
            session.before_files = None;
            session.before_state = None;
            session.state = MonitorState::Failed;
            session.error = Some(format!("The installer exited with code {code}."));
            None
        } else if now_ms().saturating_sub(session.started_at) >= MIN_AUTO_FINISH_MS {
            session.state = MonitorState::Analyzing;
            Some(session.generation)
        } else {
            session.state = MonitorState::Exited;
            None
        }
    };
    if let Some(mine) = auto_analyze {
        spawn_analyze_thread(mine);
    }
}

fn spawn_analyze_thread(mine: u64) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(SETTLE_MS));
        analyze(mine);
    });
}

fn analyze(mine: u64) {
    let (installer_path, started_at, before_state, before_files) = {
        let mut inner = lock_monitor();
        let extracted = {
            let Some(session) = inner.session.as_mut() else {
                return;
            };
            if session.generation != mine || session.state != MonitorState::Analyzing {
                return;
            }
            match (session.before_state.clone(), session.before_files.take()) {
                (Some(state), Some(files)) => Some((
                    session.installer_path.clone(),
                    session.started_at,
                    state,
                    files,
                )),
                _ => None,
            }
        };
        match extracted {
            Some(value) => value,
            None => {
                fail_analysis(&mut inner, mine, "no \"before\" snapshot is available");
                return;
            }
        }
    };

    let after_state = match capture_system_state() {
        Ok(state) => state,
        Err(error) => {
            let mut inner = lock_monitor();
            fail_analysis(&mut inner, mine, &error);
            return;
        }
    };
    let file_diff = diff_files(&before_files);
    let state_diff = diff_state(&before_state, &after_state);

    let trace = {
        let inner = lock_monitor();
        let still_ok = inner.session.as_ref().is_some_and(|session| {
            session.generation == mine && session.state == MonitorState::Analyzing
        });
        if !still_ok {
            return;
        }
        let now = now_ms();
        build_trace(
            new_trace_id(),
            &installer_path,
            now,
            now.saturating_sub(started_at),
            &state_diff,
            &file_diff,
        )
    };
    if let Err(error) = save_trace(&trace) {
        let mut inner = lock_monitor();
        fail_analysis(&mut inner, mine, &error);
        return;
    }
    let summary = summary_of(&trace);
    let mut inner = lock_monitor();
    let still_ok = inner.session.as_ref().is_some_and(|session| {
        session.generation == mine && session.state == MonitorState::Analyzing
    });
    if still_ok {
        if let Some(session) = inner.session.as_mut() {
            session.trace = Some(summary);
            session.before_state = None;
            session.before_files = None;
            session.state = MonitorState::Done;
        }
    }
}

fn fail_analysis(inner: &mut MonitorInner, mine: u64, message: &str) {
    let still_ok = inner.session.as_ref().is_some_and(|session| {
        session.generation == mine && session.state == MonitorState::Analyzing
    });
    if !still_ok {
        return;
    }
    if let Some(session) = inner.session.as_mut() {
        session.before_state = None;
        session.before_files = None;
        session.state = MonitorState::Failed;
        session.error = Some(format!("The install could not be compared: {message}"));
    }
}

/// "Done installing": take the "after" snapshot now. Allowed while the
/// installer is still running (a bootstrapper that handed off) or after it
/// closed quickly.
pub fn finish_install_monitor() -> MonitorStatus {
    let mut inner = lock_monitor();
    inner.expire_if_due();
    let Some(session) = inner.session.as_mut() else {
        return MonitorStatus::idle();
    };
    if !matches!(
        session.state,
        MonitorState::Installing | MonitorState::Exited
    ) {
        return inner.status();
    }
    session.state = MonitorState::Analyzing;
    let mine = session.generation;
    let status = inner.status();
    drop(inner);
    spawn_analyze_thread(mine);
    status
}

/// Abandons the monitor, whatever state it is in. Nothing is recorded.
pub fn cancel_install_monitor() -> MonitorStatus {
    let mut inner = lock_monitor();
    inner.clear();
    MonitorStatus::idle()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dfe-monitor-{name}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn uninstall(name: &str, size: u64) -> UninstallEntry {
        UninstallEntry {
            key: format!(
                r"HKEY_LOCAL_MACHINE\Software\Microsoft\Windows\CurrentVersion\Uninstall\{name}"
            ),
            ps_key: format!(r"HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{name}"),
            name: name.to_string(),
            publisher: "Acme Corp".to_string(),
            version: "1.0".to_string(),
            install_location: r"C:\Program Files\Acme".to_string(),
            uninstall_string: r#""C:\Program Files\Acme\uninstall.exe""#.to_string(),
            estimated_size: size,
            system_component: false,
        }
    }

    #[test]
    fn validate_installer_checks_path_extension_and_file() {
        let dir = temp_dir("validate");
        let exe = dir.join("setup.exe");
        std::fs::write(&exe, b"x").unwrap();
        let exe_text = exe.to_string_lossy().to_string();
        assert_eq!(validate_installer(&exe_text), None);
        assert_eq!(
            validate_installer("setup.exe"),
            Some("Choose an installer by its full path.")
        );
        let exe_on_other_drive = dir.join("missing.exe");
        assert_eq!(
            validate_installer(&exe_on_other_drive.to_string_lossy()),
            Some("That file does not exist.")
        );
        let txt = dir.join("notes.txt");
        std::fs::write(&txt, b"x").unwrap();
        assert_eq!(
            validate_installer(&txt.to_string_lossy()),
            Some("Only .exe and .msi installers can be monitored.")
        );
        assert_eq!(
            validate_installer(&dir.to_string_lossy()),
            Some("Only .exe and .msi installers can be monitored.")
        );
        let fake_msi = dir.join("setup.MSI");
        std::fs::write(&fake_msi, b"x").unwrap();
        assert_eq!(validate_installer(&fake_msi.to_string_lossy()), None);
        let folder_msi = dir.join("folder.msi");
        std::fs::create_dir_all(&folder_msi).unwrap();
        assert_eq!(
            validate_installer(&folder_msi.to_string_lossy()),
            Some("That is not a file.")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn choose_program_prefers_resembling_name_then_size() {
        let entries = vec![
            uninstall("Redistributable", 500),
            uninstall("Acme Setup Tool", 10),
            UninstallEntry {
                name: "Acme Hidden".to_string(),
                system_component: true,
                ..uninstall("Acme Hidden", 999)
            },
        ];
        let chosen = choose_program(&entries, r"C:\Downloads\acme-setup-tool.exe").unwrap();
        assert_eq!(chosen.program.name, "Acme Setup Tool");
        assert_eq!(chosen.others.len(), 1);
        assert_eq!(chosen.others[0].name, "Redistributable");

        let chosen = choose_program(&entries, r"C:\Downloads\unrelated.msi").unwrap();
        assert_eq!(chosen.program.name, "Redistributable");

        let only_system = vec![UninstallEntry {
            system_component: true,
            ..uninstall("Windows Component", 100)
        }];
        assert!(choose_program(&only_system, r"C:\x\setup.exe").is_none());
    }

    #[test]
    fn diff_state_finds_new_entries_and_changed_startup_values() {
        let before = SystemState {
            uninstall: vec![uninstall("Existing", 1)],
            run: vec![RunEntry {
                key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run".to_string(),
                value_name: "Acme".to_string(),
                data: r"C:\old.exe".to_string(),
            }],
            services: vec![ServiceEntry {
                name: "AcmeSvc".to_string(),
                path_name: r"C:\old.exe".to_string(),
            }],
            tasks: vec![TaskEntry {
                name: "AcmeUpdate".to_string(),
                path: r"\Acme\".to_string(),
            }],
        };
        let after = SystemState {
            uninstall: vec![uninstall("Existing", 1), uninstall("New App", 2)],
            run: vec![RunEntry {
                key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run".to_string(),
                value_name: "acme".to_string(),
                data: r"C:\new.exe".to_string(),
            }],
            services: vec![
                ServiceEntry {
                    name: "AcmeSvc".to_string(),
                    path_name: r"C:\old.exe".to_string(),
                },
                ServiceEntry {
                    name: "NewSvc".to_string(),
                    path_name: r"C:\new.exe".to_string(),
                },
            ],
            tasks: vec![
                TaskEntry {
                    name: "AcmeUpdate".to_string(),
                    path: r"\Acme\".to_string(),
                },
                TaskEntry {
                    name: "NewTask".to_string(),
                    path: r"\Acme\".to_string(),
                },
            ],
        };
        let diff = diff_state(&before, &after);
        assert_eq!(diff.uninstall.len(), 1);
        assert_eq!(diff.uninstall[0].name, "New App");
        assert_eq!(diff.run.len(), 1);
        assert_eq!(diff.run[0].data, r"C:\new.exe");
        assert_eq!(diff.services.len(), 1);
        assert_eq!(diff.services[0].name, "NewSvc");
        assert_eq!(diff.tasks.len(), 1);
        assert_eq!(diff.tasks[0].name, "NewTask");
    }

    #[test]
    fn file_diff_groups_new_folders_and_skips_churning_ones() {
        let root = temp_dir("files");
        let existing = root.join("Existing");
        std::fs::create_dir_all(&existing).unwrap();
        std::fs::write(existing.join("old.txt"), b"old").unwrap();
        let roots = vec![(root.clone(), 4)];
        let before = capture_files_with(&roots, 10_000, 60_000);

        std::fs::create_dir_all(root.join("NewApp").join("nested")).unwrap();
        std::fs::write(root.join("NewApp").join("nested").join("a.dll"), b"12345").unwrap();
        std::fs::write(root.join("NewFile.txt"), b"abc").unwrap();
        std::fs::create_dir_all(root.join("Temp")).unwrap();
        std::fs::write(root.join("Temp").join("ignored.tmp"), b"x").unwrap();
        std::fs::write(existing.join("old.txt"), b"changed size").unwrap();

        let diff = diff_files_with(&before, &roots, 10_000, 60_000);
        assert_eq!(diff.modified, 1);
        assert!(!diff.truncated);
        assert!(!diff.added_truncated);
        assert!(
            diff.added
                .iter()
                .any(|entry| entry.path.ends_with("NewFile.txt")
                    && !entry.is_directory
                    && entry.size_bytes == Some(3))
        );
        let new_folder = diff
            .added
            .iter()
            .find(|entry| entry.path.ends_with("NewApp"))
            .expect("new folder reported");
        assert!(new_folder.is_directory);
        assert_eq!(new_folder.size_bytes, Some(5));
        assert!(!diff.added.iter().any(|entry| entry.path.ends_with("a.dll")));
        let churn = root.join("Temp");
        assert!(
            !diff
                .added
                .iter()
                .any(|entry| Path::new(&entry.path).starts_with(&churn))
        );

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn build_trace_records_program_registry_tasks_and_partial() {
        let state_diff = StateDiff {
            uninstall: vec![uninstall("Acme Tool", 42)],
            run: vec![RunEntry {
                key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run".to_string(),
                value_name: "Acme".to_string(),
                data: r"C:\Program Files\Acme\acme.exe".to_string(),
            }],
            services: vec![ServiceEntry {
                name: "AcmeSvc".to_string(),
                path_name: r#""C:\Program Files\Acme\svc.exe""#.to_string(),
            }],
            tasks: vec![
                TaskEntry {
                    name: "AcmeUpdate".to_string(),
                    path: r"\Acme\".to_string(),
                },
                TaskEntry {
                    name: "Update".to_string(),
                    path: r"\Microsoft\Windows\UpdateOrchestrator\".to_string(),
                },
            ],
        };
        let file_diff = FileDiff {
            added: vec![TraceFileEntry {
                path: r"C:\Program Files\Acme".to_string(),
                is_directory: true,
                size_bytes: Some(123),
            }],
            modified: 2,
            added_truncated: false,
            truncated: true,
        };
        let trace = build_trace(
            new_trace_id(),
            r"C:\Downloads\AcmeTool-Setup.exe",
            1_700_000_000_000,
            25_000,
            &state_diff,
            &file_diff,
        );
        let program = trace.program.as_ref().unwrap();
        assert_eq!(program.name, "Acme Tool");
        assert_eq!(
            program.registry_key.as_deref(),
            Some(r"HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Acme Tool")
        );
        assert_eq!(trace.registry.len(), 2);
        assert_eq!(trace.registry[0].value_name, None);
        assert_eq!(trace.registry[1].value_name.as_deref(), Some("Acme"));
        assert_eq!(trace.services.len(), 1);
        assert_eq!(trace.tasks.len(), 1);
        assert_eq!(trace.tasks[0].name, "AcmeUpdate");
        assert_eq!(trace.modified_file_count, 2);
        assert!(trace.partial);
        assert_eq!(trace.files.len(), 1);
    }

    #[test]
    fn cancel_returns_to_idle() {
        let status = cancel_install_monitor();
        assert_eq!(status.state, MonitorState::Idle);
        assert_eq!(monitor_status().state, MonitorState::Idle);
    }
}
