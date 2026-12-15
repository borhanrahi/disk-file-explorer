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
            });
        }
    }

    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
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
