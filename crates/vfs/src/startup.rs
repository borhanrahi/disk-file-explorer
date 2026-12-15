//! Startup entries: the Run keys and the Startup folders.

use dfe_core::StartupEntry;

#[cfg(windows)]
pub fn startup_entries() -> Vec<StartupEntry> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};

    let mut out = Vec::new();
    let keys = [
        (
            RegKey::predef(HKEY_CURRENT_USER),
            "HKCU",
            r"Software\Microsoft\Windows\CurrentVersion\Run",
            "HKCU Run",
        ),
        (
            RegKey::predef(HKEY_LOCAL_MACHINE),
            "HKLM",
            r"Software\Microsoft\Windows\CurrentVersion\Run",
            "HKLM Run",
        ),
        (
            RegKey::predef(HKEY_LOCAL_MACHINE),
            "HKLM",
            r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run",
            "HKLM Run (32-bit)",
        ),
        (
            RegKey::predef(HKEY_CURRENT_USER),
            "HKCU",
            r"Software\Microsoft\Windows\CurrentVersion\RunOnce",
            "HKCU RunOnce",
        ),
        (
            RegKey::predef(HKEY_LOCAL_MACHINE),
            "HKLM",
            r"Software\Microsoft\Windows\CurrentVersion\RunOnce",
            "HKLM RunOnce",
        ),
        (
            RegKey::predef(HKEY_LOCAL_MACHINE),
            "HKLM",
            r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\RunOnce",
            "HKLM RunOnce (32-bit)",
        ),
        (
            RegKey::predef(HKEY_CURRENT_USER),
            "HKCU",
            r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run",
            "HKCU Run (policy)",
        ),
        (
            RegKey::predef(HKEY_LOCAL_MACHINE),
            "HKLM",
            r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run",
            "HKLM Run (policy)",
        ),
    ];
    for (root, hive, path, source) in keys {
        let Ok(key) = root.open_subkey_with_flags(path, KEY_READ) else {
            continue;
        };
        for (name, value) in key.enum_values().flatten() {
            let command = value.to_string();
            if command.trim().is_empty() {
                continue;
            }
            out.push(StartupEntry {
                location: format!("{hive}\\{path}\\{name}"),
                name,
                command,
                source: source.to_string(),
                enabled: true,
            });
        }
    }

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
            });
        }
    }

    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    // Windows keeps the enabled/disabled decision outside the Run key.
    for entry in out.iter_mut() {
        if let Some(enabled) = approved_enabled(entry) {
            entry.enabled = enabled;
        }
    }
    out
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
    if entry
        .location
        .to_ascii_lowercase()
        .contains("programdata")
    {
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
    Some(value.bytes.first().map(|byte| byte & 1 == 0).unwrap_or(true))
}

/// Flip the StartupApproved decision for one entry. This is the same
/// mechanism Task Manager uses, so the entry stays but stops running.
#[cfg(windows)]
pub fn set_startup_enabled(entry: &StartupEntry, enabled: bool) -> Result<(), String> {
    use winreg::RegValue;
    use winreg::enums::{KEY_READ, KEY_WRITE, REG_BINARY};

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
    use super::toggle_bytes;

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
}
