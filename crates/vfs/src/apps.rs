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
    store_apps(&mut apps);
    unregistered_apps(&mut apps);

    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    apps.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name) && a.version == b.version);
    apps
}

/// Program folders under Program Files that no registry entry claims. They are
/// what an uninstaller that forgot its registry entry leaves behind.
#[cfg(windows)]
fn unregistered_apps(out: &mut Vec<InstalledApp>) {
    use dfe_core::InstallScope;

    let claimed: Vec<String> = out
        .iter()
        .filter_map(|app| app.install_location.as_deref())
        .map(normalize_folder)
        .collect();
    let mut roots: Vec<std::path::PathBuf> = Vec::new();
    for variable in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(path) = std::env::var_os(variable) {
            roots.push(std::path::PathBuf::from(path));
        }
    }
    if let Some(base) = std::env::var_os("LOCALAPPDATA") {
        roots.push(std::path::PathBuf::from(base).join("Programs"));
    }

    for (path, name) in unregistered_in(&roots, &claimed) {
        out.push(InstalledApp {
            id: format!("unregistered:{path}"),
            name,
            version: None,
            publisher: None,
            install_location: Some(path),
            uninstall_string: None,
            quiet_uninstall_string: None,
            install_date: None,
            estimated_size: None,
            scope: InstallScope::Machine,
        });
    }
}

/// (path, folder name) for each program-looking folder no claim covers.
#[cfg(windows)]
fn unregistered_in(
    roots: &[std::path::PathBuf],
    claimed: &[String],
) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let normalized = normalize_folder(&path.to_string_lossy());
            if claimed.iter().any(|parent| normalized.starts_with(parent.as_str())) {
                continue;
            }
            // Only offer something that actually looks like a program.
            if !holds_executable(&path) {
                continue;
            }
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            if !name.is_empty() {
                found.push((path.to_string_lossy().to_string(), name));
            }
        }
    }
    found
}

#[cfg(windows)]
fn normalize_folder(path: &str) -> String {
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

#[cfg(windows)]
fn holds_executable(folder: &std::path::Path) -> bool {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .path()
            .extension()
            .map(|extension| extension.eq_ignore_ascii_case("exe"))
            .unwrap_or(false)
    })
}

/// Microsoft Store / AppX packages: the uninstall registry never lists them.
#[cfg(windows)]
fn store_apps(out: &mut Vec<InstalledApp>) {
    const SCRIPT: &str = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; \
        Get-AppxPackage | Where-Object { -not $_.IsFramework } | ForEach-Object { \
        $display = ''; try { $display = (Get-AppxPackageManifest $_).Package.Properties.DisplayName } catch {}; \
        \"$($_.Name)`t$($_.PackageFullName)`t$($_.Version)`t$($_.Publisher)`t$($_.InstallLocation)`t$display\" }";
    let Ok(output) = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .output()
    else {
        return;
    };
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        if let Some(app) = parse_store_line(line) {
            out.push(app);
        }
    }
}

/// One tab-separated `Get-AppxPackage` line. Kept separate so it is testable.
pub(crate) fn parse_store_line(line: &str) -> Option<InstalledApp> {
    use dfe_core::InstallScope;

    let mut parts = line.split('\t');
    let package = parts.next()?.trim();
    let full_name = parts.next()?.trim();
    if package.is_empty() || full_name.is_empty() {
        return None;
    }
    let version = clean(parts.next().map(str::to_string));
    let publisher = clean(parts.next().map(str::to_string));
    let location = clean_path(parts.next().map(str::to_string));
    // Manifest display names are often a resource indirection.
    let display = parts.next().unwrap_or("").trim();
    let name = if display.is_empty() || display.starts_with("ms-resource:") {
        package.to_string()
    } else {
        display.to_string()
    };
    Some(InstalledApp {
        id: format!("store:{package}"),
        name,
        version,
        publisher,
        install_location: location,
        uninstall_string: Some(format!(
            "powershell -NoProfile -Command \"Remove-AppxPackage -Package {full_name}\""
        )),
        quiet_uninstall_string: None,
        install_date: None,
        estimated_size: None,
        scope: InstallScope::User,
    })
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

#[cfg(test)]
mod tests {
    use super::{normalize_folder, parse_store_line, unregistered_in};

    #[test]
    fn unclaimed_program_folders_are_found() {
        let root = std::env::temp_dir().join(format!("dfe-programs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let claimed = root.join("Claimed App");
        let unclaimed = root.join("Forgotten App");
        let empty = root.join("Empty Folder");
        std::fs::create_dir_all(&claimed).unwrap();
        std::fs::create_dir_all(&unclaimed).unwrap();
        std::fs::create_dir_all(&empty).unwrap();
        std::fs::write(claimed.join("app.exe"), b"x").unwrap();
        std::fs::write(unclaimed.join("tool.exe"), b"x").unwrap();

        let found = unregistered_in(
            std::slice::from_ref(&root),
            &[normalize_folder(&claimed.to_string_lossy())],
        );

        assert_eq!(found.len(), 1);
        assert!(found[0].1.contains("Forgotten App"));

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_store_line_becomes_an_app() {
        let line = "Microsoft.WindowsCalculator\tMicrosoft.WindowsCalculator_11.2210.0.0_x64__8wekyb3d8bbwe\t11.2210.0.0\tCN=Microsoft Corporation\tC:\\Program Files\\WindowsApps\\Microsoft.WindowsCalculator_11.2210.0.0_x64__8wekyb3d8bbwe\tCalculator";
        let app = parse_store_line(line).unwrap();
        assert_eq!(app.name, "Calculator");
        assert_eq!(app.id, "store:Microsoft.WindowsCalculator");
        assert!(app
            .uninstall_string
            .as_deref()
            .unwrap()
            .contains("Remove-AppxPackage"));
    }

    #[test]
    fn resource_display_names_fall_back_to_the_package_name() {
        let line = "Vendor.App\tVendor.App_1.0.0.0_x64__abc\t1.0.0.0\tCN=Vendor\t\tms-resource:AppName";
        let app = parse_store_line(line).unwrap();
        assert_eq!(app.name, "Vendor.App");
    }
}
