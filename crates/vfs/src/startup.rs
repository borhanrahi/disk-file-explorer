//! Startup entries: the Run keys, the Startup folders, scheduled tasks,
//! automatic services and Store startup tasks.
//!
//! Windows spreads this over four mechanisms and keeps the enabled/disabled
//! decision somewhere else again (`StartupApproved`). Only the Run keys and the
//! Startup folders can be switched from here; the rest are listed with a note
//! about the place that owns them.

use dfe_core::StartupEntry;

#[cfg(windows)]
pub fn startup_entries() -> Vec<StartupEntry> {
    let mut out = Vec::new();
    run_keys(&mut out);
    startup_folders(&mut out);
    scheduled_tasks(&mut out);
    automatic_services(&mut out);
    store_startup_tasks(&mut out);

    out.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.source.cmp(&b.source))
    });
    // Windows keeps the enabled/disabled decision outside the Run key.
    for entry in out.iter_mut().filter(|entry| entry.manageable) {
        if let Some(enabled) = approved_enabled(entry) {
            entry.enabled = enabled;
        }
    }
    out
}

#[cfg(windows)]
fn run_keys(out: &mut Vec<StartupEntry>) {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};

    let keys = [
        (
            RegKey::predef(HKEY_CURRENT_USER),
            "HKCU",
            r"Software\Microsoft\Windows\CurrentVersion\Run",
            "HKCU Run",
            true,
        ),
        (
            RegKey::predef(HKEY_LOCAL_MACHINE),
            "HKLM",
            r"Software\Microsoft\Windows\CurrentVersion\Run",
            "HKLM Run",
            true,
        ),
        (
            RegKey::predef(HKEY_LOCAL_MACHINE),
            "HKLM",
            r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run",
            "HKLM Run (32-bit)",
            true,
        ),
        (
            RegKey::predef(HKEY_CURRENT_USER),
            "HKCU",
            r"Software\Microsoft\Windows\CurrentVersion\RunOnce",
            "HKCU RunOnce",
            true,
        ),
        (
            RegKey::predef(HKEY_LOCAL_MACHINE),
            "HKLM",
            r"Software\Microsoft\Windows\CurrentVersion\RunOnce",
            "HKLM RunOnce",
            true,
        ),
        (
            RegKey::predef(HKEY_LOCAL_MACHINE),
            "HKLM",
            r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\RunOnce",
            "HKLM RunOnce (32-bit)",
            true,
        ),
        (
            RegKey::predef(HKEY_CURRENT_USER),
            "HKCU",
            r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run",
            "HKCU Run (policy)",
            false,
        ),
        (
            RegKey::predef(HKEY_LOCAL_MACHINE),
            "HKLM",
            r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run",
            "HKLM Run (policy)",
            false,
        ),
    ];
    for (root, hive, path, source, manageable) in keys {
        let Ok(key) = root.open_subkey_with_flags(path, KEY_READ) else {
            continue;
        };
        for (name, value) in key.enum_values().flatten() {
            let command = value.to_string();
            if command.trim().is_empty() {
                continue;
            }
            let location = format!("{hive}\\{path}\\{name}");
            out.push(if manageable {
                StartupEntry {
                    location,
                    name,
                    command,
                    source: source.to_string(),
                    enabled: true,
                    manageable: true,
                    note: None,
                }
            } else {
                StartupEntry::read_only(
                    name,
                    command,
                    source,
                    location,
                    true,
                    "Set by Group Policy - change it in the policy editor",
                )
            });
        }
    }
}

#[cfg(windows)]
fn startup_folders(out: &mut Vec<StartupEntry>) {
    let folders = [
        (
            std::env::var_os("APPDATA").map(std::path::PathBuf::from),
            "Startup folder",
        ),
        (
            std::env::var_os("PROGRAMDATA").map(std::path::PathBuf::from),
            "Common startup",
        ),
    ];
    for (root, source) in folders {
        let Some(root) = root else {
            continue;
        };
        let folder = root
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Startup");
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                continue;
            }
            out.push(StartupEntry {
                name: entry.file_name().to_string_lossy().to_string(),
                command: path.to_string_lossy().to_string(),
                source: source.to_string(),
                location: path.to_string_lossy().to_string(),
                enabled: true,
                manageable: true,
                note: None,
            });
        }
    }
}

/// Scheduled tasks, read through the Task Scheduler service so no elevation
/// is needed. Windows' own `\Microsoft\` subtree is skipped, which leaves the
/// tasks a user or an installer created.
#[cfg(windows)]
fn scheduled_tasks(out: &mut Vec<StartupEntry>) {
    const SCRIPT: &str = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; \
        Get-ScheduledTask | Where-Object { $_.TaskPath -notlike '\\Microsoft\\*' } | ForEach-Object { \
        $action = $_.Actions | Select-Object -First 1; \
        \"$($_.TaskPath)$($_.TaskName)`t$($_.State)`t$($action.Execute) $($action.Arguments)\" }";
    let Ok(output) = crate::hidden_command("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .output()
    else {
        return;
    };
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        if let Some(entry) = parse_scheduled_task(line) {
            out.push(entry);
        }
    }
}

/// One tab-separated `Get-ScheduledTask` line: full path, state, action.
/// Kept separate so it is testable.
pub(crate) fn parse_scheduled_task(line: &str) -> Option<StartupEntry> {
    let mut parts = line.splitn(3, '\t');
    let name = parts.next()?.trim();
    let state = parts.next()?.trim();
    let command = parts.next().unwrap_or("").trim();
    if name.is_empty() {
        return None;
    }
    // A task whose action is a COM handler runs no program of its own.
    if command.is_empty() {
        return None;
    }
    Some(StartupEntry::read_only(
        name.trim_start_matches('\\').to_string(),
        command.to_string(),
        "Scheduled task",
        name.to_string(),
        !state.eq_ignore_ascii_case("Disabled"),
        "Switch it in Task Scheduler (taskschd.msc)",
    ))
}

/// Auto-start services that are not part of Windows itself. Drivers and the
/// `System32`/`SysWOW64` images are skipped: they are the operating system,
/// not something a user installed.
#[cfg(windows)]
fn automatic_services(out: &mut Vec<StartupEntry>) {
    use winreg::RegKey;
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};

    const SERVICES: &str = r"SYSTEM\CurrentControlSet\Services";
    let Ok(root) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(SERVICES, KEY_READ)
    else {
        return;
    };
    for name in root.enum_keys().flatten() {
        let Ok(key) = root.open_subkey_with_flags(&name, KEY_READ) else {
            continue;
        };
        // 2 = automatic, 3 = manual, 4 = disabled, 0/1 = boot/system driver.
        let start: u32 = key.get_value("Start").unwrap_or(3);
        if start != 2 {
            continue;
        }
        // 0x10 own process, 0x20 shared process; anything else is a driver.
        let kind: u32 = key.get_value("Type").unwrap_or(0x10);
        if kind & 0x30 == 0 {
            continue;
        }
        let image: String = key.get_value("ImagePath").unwrap_or_default();
        let command = expand_variables(image.trim());
        let lower = command.to_lowercase();
        if command.is_empty()
            || lower.contains("\\system32\\")
            || lower.contains("\\syswow64\\")
            || lower.contains("%systemroot%")
        {
            continue;
        }
        let display: String = key.get_value("DisplayName").unwrap_or_default();
        // Localised service names are resource references; the key name reads
        // better than "@%SystemRoot%\...,-1234".
        let label = if display.trim().is_empty() || display.starts_with('@') {
            name.clone()
        } else {
            display
        };
        out.push(StartupEntry::read_only(
            label,
            command,
            "Automatic service",
            format!(r"HKLM\{SERVICES}\{name}"),
            true,
            "Switch it in Services (services.msc)",
        ));
    }
}

/// Expand `%SystemRoot%`-style variables in a stored service path.
fn expand_variables(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let name = &after[..end];
        match std::env::var(name) {
            Ok(expanded) => out.push_str(&expanded),
            Err(_) => {
                out.push('%');
                out.push_str(name);
                out.push('%');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Store (UWP) startup tasks: one subkey per registered task under the
/// package's own AppModel data, with a `State` value for the decision.
#[cfg(windows)]
fn store_startup_tasks(out: &mut Vec<StartupEntry>) {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};

    const APPMODEL: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";
    let Ok(root) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(APPMODEL, KEY_READ)
    else {
        return;
    };
    for package in root.enum_keys().flatten() {
        let Ok(package_key) = root.open_subkey_with_flags(&package, KEY_READ) else {
            continue;
        };
        for task in package_key.enum_keys().flatten() {
            let Ok(task_key) = package_key.open_subkey_with_flags(&task, KEY_READ) else {
                continue;
            };
            let Ok(state) = task_key.get_value::<u32, _>("State") else {
                continue;
            };
            // 0 = not registered, 1 = disabled, 2 = enabled.
            if state == 0 {
                continue;
            }
            let location = format!("HKCU\\{APPMODEL}\\{package}\\{task}");
            out.push(StartupEntry::read_only(
                task,
                package.clone(),
                "Store startup task",
                location,
                state == 2,
                "Switch it in Settings > Apps > Startup",
            ));
        }
    }
}

const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

/// Where Windows records the decision for this entry, as (hive, subkey).
#[cfg(windows)]
fn approved_subkey(entry: &StartupEntry) -> Option<(&'static str, String)> {
    if let Some(rest) = entry.location.strip_prefix("HKCU\\") {
        let kind = if rest.to_ascii_lowercase().contains("startup") {
            "StartupFolder"
        } else if rest.to_ascii_lowercase().contains("policies") {
            // Policy-enforced: Windows keeps no decision to toggle.
            return None;
        } else {
            "Run"
        };
        return Some(("HKCU", format!("{APPROVED}\\{kind}")));
    }
    if let Some(rest) = entry.location.strip_prefix("HKLM\\") {
        let kind = if rest.contains("WOW6432Node") {
            "Run32"
        } else if rest.to_ascii_lowercase().contains("policies") {
            return None;
        } else {
            "Run"
        };
        return Some(("HKLM", format!("{APPROVED}\\{kind}")));
    }
    // A file in a Startup folder.
    if entry.location.to_ascii_lowercase().contains("programdata") {
        Some(("HKLM", format!("{APPROVED}\\StartupFolder")))
    } else {
        Some(("HKCU", format!("{APPROVED}\\StartupFolder")))
    }
}

#[cfg(windows)]
fn approved_root(hive: &str) -> winreg::RegKey {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    if hive == "HKCU" {
        RegKey::predef(HKEY_CURRENT_USER)
    } else {
        RegKey::predef(HKEY_LOCAL_MACHINE)
    }
}

/// Whether Windows will run this entry at sign-in, from StartupApproved.
#[cfg(windows)]
fn approved_enabled(entry: &StartupEntry) -> Option<bool> {
    use winreg::enums::KEY_READ;

    let (hive, subkey) = approved_subkey(entry)?;
    let key = approved_root(hive)
        .open_subkey_with_flags(subkey, KEY_READ)
        .ok()?;
    let value = key.get_raw_value(&entry.name).ok()?;
    // Low bit of the first byte: odd means disabled.
    Some(
        value
            .bytes
            .first()
            .map(|byte| byte & 1 == 0)
            .unwrap_or(true),
    )
}

/// Flip the StartupApproved decision for one entry. This is the same
/// mechanism Task Manager uses, so the entry stays but stops running.
#[cfg(windows)]
pub fn set_startup_enabled(entry: &StartupEntry, enabled: bool) -> Result<(), String> {
    use winreg::RegValue;
    use winreg::enums::{KEY_READ, KEY_WRITE, REG_BINARY};

    if !entry.manageable {
        return Err(entry
            .note
            .clone()
            .unwrap_or_else(|| "This entry cannot be switched here".to_string()));
    }
    let (hive, subkey) =
        approved_subkey(entry).ok_or("This entry has no StartupApproved decision")?;
    let key = match approved_root(hive).open_subkey_with_flags(&subkey, KEY_READ | KEY_WRITE) {
        Ok(key) => key,
        Err(_) => approved_root(hive)
            .create_subkey(&subkey)
            .map(|(key, _)| key)
            .map_err(|error| error.to_string())?,
    };
    let previous = key.get_raw_value(&entry.name).ok().map(|value| value.bytes);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    let bytes = toggle_bytes(enabled, previous.as_deref(), now);
    key.set_raw_value(
        &entry.name,
        &RegValue {
            bytes: bytes.into(),
            vtype: REG_BINARY,
        },
    )
    .map_err(|error| error.to_string())
}

#[cfg(not(windows))]
pub fn set_startup_enabled(_entry: &StartupEntry, _enabled: bool) -> Result<(), String> {
    Err("Startup entries are Windows-only".to_string())
}

/// The 12-byte StartupApproved value: state in the low bit of the first byte,
/// a FILETIME of the change in the rest.
pub fn toggle_bytes(enabled: bool, previous: Option<&[u8]>, now_secs: u64) -> Vec<u8> {
    let mut bytes = vec![0u8; 12];
    match previous {
        Some(previous) => {
            let length = previous.len().min(12);
            bytes[..length].copy_from_slice(&previous[..length]);
        }
        None => bytes[0] = 2,
    }
    if enabled {
        bytes[0] &= !1;
    } else {
        bytes[0] |= 1;
    }
    // FILETIME: 100 ns ticks since 1601.
    let filetime = now_secs
        .saturating_add(11_644_473_600)
        .saturating_mul(10_000_000);
    bytes[1..9].copy_from_slice(&filetime.to_le_bytes());
    bytes
}

#[cfg(not(windows))]
pub fn startup_entries() -> Vec<StartupEntry> {
    Vec::new()
}

#[cfg(windows)]
pub fn delete_startup_entry(entry: &StartupEntry) -> Result<(), String> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_WRITE};

    if !entry.manageable {
        return Err(entry
            .note
            .clone()
            .unwrap_or_else(|| "This entry cannot be removed here".to_string()));
    }
    if let Some(rest) = entry.location.strip_prefix("HKCU\\") {
        let (path, name) = rest.rsplit_once('\\').ok_or("Invalid startup key")?;
        let key = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(path, KEY_WRITE)
            .map_err(|error| error.to_string())?;
        return key.delete_value(name).map_err(|error| error.to_string());
    }
    if let Some(rest) = entry.location.strip_prefix("HKLM\\") {
        let (path, name) = rest.rsplit_once('\\').ok_or("Invalid startup key")?;
        let key = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(path, KEY_WRITE)
            .map_err(|error| error.to_string())?;
        return key.delete_value(name).map_err(|error| error.to_string());
    }
    std::fs::remove_file(&entry.location).map_err(|error| error.to_string())
}

#[cfg(not(windows))]
pub fn delete_startup_entry(_entry: &StartupEntry) -> Result<(), String> {
    Err("Startup entries are Windows-only".to_string())
}

#[cfg(test)]
mod tests {
    use super::{expand_variables, parse_scheduled_task, toggle_bytes};

    #[test]
    fn toggling_sets_the_low_bit_and_the_timestamp() {
        let enabled = toggle_bytes(true, None, 1_700_000_000);
        assert_eq!(enabled[0], 2);
        assert_eq!(toggle_bytes(false, None, 0)[0], 3);
        // The bit is cleared or set whatever came before.
        let previous = [0x07u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(toggle_bytes(true, Some(&previous), 0)[0], 6);
        let previous = [0x06u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(toggle_bytes(false, Some(&previous), 0)[0], 7);
        let filetime = (1_700_000_000u64 + 11_644_473_600) * 10_000_000;
        assert_eq!(&enabled[1..9], &filetime.to_le_bytes());
        assert_eq!(enabled.len(), 12);
    }

    #[test]
    fn a_scheduled_task_becomes_a_read_only_entry() {
        let line = "\\Vendor Agent\tReady\tC:\\Tools\\agent.exe --quiet";
        let entry = parse_scheduled_task(line).unwrap();
        assert_eq!(entry.name, "Vendor Agent");
        assert_eq!(entry.command, r"C:\Tools\agent.exe --quiet");
        assert!(entry.enabled);
        assert!(!entry.manageable);
        assert!(entry.note.unwrap().contains("Task Scheduler"));
    }

    #[test]
    fn a_disabled_task_reads_as_off() {
        let entry = parse_scheduled_task("\\Backup\tDisabled\tC:\\Tools\\backup.exe").unwrap();
        assert!(!entry.enabled);
    }

    #[test]
    fn a_com_handler_task_is_not_a_program() {
        // No action program: the task only fires a COM handler.
        assert!(parse_scheduled_task("\\Handler\tReady\t").is_none());
        assert!(parse_scheduled_task("").is_none());
    }

    #[test]
    fn service_paths_expand_their_variables() {
        let expanded = expand_variables(r"C:\Program Files\Vendor\svc.exe -k run");
        assert_eq!(expanded, r"C:\Program Files\Vendor\svc.exe -k run");
        let unknown = expand_variables("%DFE_SURELY_MISSING%\\x.exe");
        assert_eq!(unknown, "%DFE_SURELY_MISSING%\\x.exe");
    }
}
