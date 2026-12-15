//! Installed-application inventory.
//!
//! On Windows this reads the uninstall keys from both registry views (64-bit
//! and `WOW6432Node`) for the machine and the current user. Other platforms
//! return an empty inventory until their package sources are wired up.

use dfe_core::InstalledApp;

#[cfg(windows)]
pub fn installed_apps() -> Vec<InstalledApp> {
    use dfe_core::InstallScope;
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    const UNINSTALL_32: &str =
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";

    let mut apps = Vec::new();
    read_key(
        RegKey::predef(HKEY_LOCAL_MACHINE),
        UNINSTALL,
        InstallScope::Machine,
        &mut apps,
    );
    read_key(
        RegKey::predef(HKEY_LOCAL_MACHINE),
        UNINSTALL_32,
        InstallScope::Machine,
        &mut apps,
    );
    read_key(
        RegKey::predef(HKEY_CURRENT_USER),
        UNINSTALL,
        InstallScope::User,
        &mut apps,
    );
    read_key(
        RegKey::predef(HKEY_CURRENT_USER),
        UNINSTALL_32,
        InstallScope::User,
        &mut apps,
    );

    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    apps.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name) && a.version == b.version);
    apps
}

#[cfg(windows)]
fn read_key(
    root: winreg::RegKey,
    path: &str,
    scope: dfe_core::InstallScope,
    out: &mut Vec<InstalledApp>,
) {
    use winreg::enums::KEY_READ;

    let Ok(key) = root.open_subkey_with_flags(path, KEY_READ) else {
        return;
    };
    for id in key.enum_keys().flatten() {
        let Ok(app) = key.open_subkey_with_flags(&id, KEY_READ) else {
            continue;
        };
        let name: String = app.get_value("DisplayName").unwrap_or_default();
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        let system: u32 = app.get_value("SystemComponent").unwrap_or(0);
        if system == 1 {
            continue;
        }
        if app.get_value::<String, _>("ParentKeyName").is_ok() {
            continue;
        }
        let release_type: String = app.get_value("ReleaseType").unwrap_or_default();
        if release_type.eq_ignore_ascii_case("Update") || release_type.eq_ignore_ascii_case("Hotfix")
        {
            continue;
        }
        let estimated_size: Option<u32> = app.get_value("EstimatedSize").ok();
        out.push(InstalledApp {
            id: format!("{path}\\{id}"),
            name: name.to_string(),
            version: clean(app.get_value("DisplayVersion").ok()),
            publisher: clean(app.get_value("Publisher").ok()),
            install_location: clean_path(app.get_value("InstallLocation").ok()),
            uninstall_string: clean(app.get_value("UninstallString").ok()),
            quiet_uninstall_string: clean(app.get_value("QuietUninstallString").ok()),
            install_date: clean(app.get_value("InstallDate").ok()),
            estimated_size: estimated_size.map(|kb| u64::from(kb) * 1024),
            scope,
        });
    }
}

#[cfg(not(windows))]
pub fn installed_apps() -> Vec<InstalledApp> {
    Vec::new()
}

/// Paths in the registry are often wrapped in quotes; the filesystem API is not.
#[cfg(windows)]
fn clean_path(value: Option<String>) -> Option<String> {
    clean(value)
        .map(|value| value.trim_matches('"').trim().to_string())
        .filter(|value| !value.is_empty())
}

#[cfg(windows)]
fn clean(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}
