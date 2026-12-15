//! Installed-application inventory.
//!
//! On Windows this reads the uninstall keys from both registry views (64-bit
//! and `WOW6432Node`) for the machine and the current user. Other platforms
//! return an empty inventory until their package sources are wired up.

use dfe_core::InstalledApp;

/// A measured folder size is trusted as-is for a day, and reused for a month.
const SIZE_FRESH_SECONDS: u64 = 24 * 60 * 60;
const SIZE_USABLE_SECONDS: u64 = 30 * SIZE_FRESH_SECONDS;

/// Chocolatey packages, read from Chocolatey's own library folder.
#[cfg(windows)]
fn chocolatey_apps(out: &mut Vec<InstalledApp>) {
    use dfe_core::InstallScope;

    let root = std::env::var_os("ChocolateyInstall")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\ProgramData\chocolatey"));
    let Ok(packages) = std::fs::read_dir(root.join("lib")) else {
        return;
    };
    for package in packages.flatten() {
        if !package.path().is_dir() {
            continue;
        }
        let Some(nuspec) = find_nuspec(&package.path()) else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(nuspec) else {
            continue;
        };
        let folder_name = package.file_name().to_string_lossy().to_string();
        let id = xml_tag(&text, "id").unwrap_or_else(|| folder_name.clone());
        out.push(InstalledApp {
            id: format!("choco:{id}"),
            name: xml_tag(&text, "title").unwrap_or_else(|| id.clone()),
            version: xml_tag(&text, "version"),
            publisher: xml_tag(&text, "authors"),
            install_location: Some(package.path().to_string_lossy().to_string()),
            uninstall_string: Some(format!("choco uninstall {id} -y")),
            quiet_uninstall_string: None,
            install_date: None,
            estimated_size: None,
            scope: InstallScope::Machine,
        });
    }
}

/// The `.nuspec` of a Chocolatey package: beside the folder or one level in.
#[cfg(windows)]
fn find_nuspec(folder: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut dirs = vec![folder.to_path_buf()];
    if let Ok(entries) = std::fs::read_dir(folder) {
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                dirs.push(entry.path());
            }
        }
    }
    for dir in dirs {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path
                    .extension()
                    .map(|extension| extension.eq_ignore_ascii_case("nuspec"))
                    .unwrap_or(false)
                {
                    return Some(path);
                }
            }
        }
    }
    None
}

/// The text of the first `<tag>...</tag>` in a small XML document.
pub(crate) fn xml_tag(text: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&close)? + start;
    let value = text[start..end].trim();
    (!value.is_empty()).then(|| value.to_string())
}
/// Only the top level is read, and only exe names that clearly mean
/// "uninstaller" (unins000.exe, Uninstall Foo.exe, uninstaller.exe).
pub fn find_uninstaller(install_location: Option<&str>) -> Option<String> {
    let folder = std::path::Path::new(install_location?);
    let entries = std::fs::read_dir(folder).ok()?;
    let mut candidates: Vec<std::path::PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .map(|extension| extension.eq_ignore_ascii_case("exe"))
                .unwrap_or(false)
        })
        .filter(|path| {
            let stem = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            stem.starts_with("unins") || stem.contains("uninstall")
        })
        .collect();
    candidates.sort();
    candidates
        .into_iter()
        .next()
        .map(|path| path.to_string_lossy().to_string())
}

/// Measure each app's install folder, reusing remembered sizes.
/// Returns (app id, bytes) for the apps that have a folder.
pub fn measure_app_sizes(apps: &[InstalledApp]) -> Vec<(String, u64)> {
    match crate::data_dir().map(|dir| dir.join("app-sizes.txt")) {
        Some(store) => measure_app_sizes_in(&store, apps),
        None => Vec::new(),
    }
}

/// Same, with the store file given (tests choose their own).
pub fn measure_app_sizes_in(
    store: &std::path::Path,
    apps: &[InstalledApp],
) -> Vec<(String, u64)> {
    use std::collections::BTreeMap;

    let now = now_seconds();
    let mut remembered: BTreeMap<String, (u64, u64)> = load_sizes(store, now);
    let mut out = Vec::new();
    for app in apps {
        let Some(location) = app.install_location.as_deref() else {
            continue;
        };
        if location.trim().is_empty() {
            continue;
        }
        let key = location
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase();
        let size = match remembered.get(&key) {
            Some((size, at)) if now.saturating_sub(*at) < SIZE_FRESH_SECONDS => *size,
            _ => {
                let size = crate::cleanup::dir_size(std::path::Path::new(location));
                remembered.insert(key, (size, now));
                size
            }
        };
        out.push((app.id.clone(), size));
    }
    save_sizes(store, &remembered);
    out
}

fn load_sizes(
    store: &std::path::Path,
    now: u64,
) -> std::collections::BTreeMap<String, (u64, u64)> {
    let mut map = std::collections::BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(store) else {
        return map;
    };
    for line in text.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(size), Some(at), Some(path)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(size), Ok(at)) = (size.parse::<u64>(), at.parse::<u64>()) else {
            continue;
        };
        if now.saturating_sub(at) <= SIZE_USABLE_SECONDS {
            map.insert(path.to_string(), (size, at));
        }
    }
    map
}

fn save_sizes(store: &std::path::Path, sizes: &std::collections::BTreeMap<String, (u64, u64)>) {
    if let Some(parent) = store.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let text: String = sizes
        .iter()
        .map(|(path, (size, at))| format!("{size}\t{at}\t{path}\n"))
        .collect();
    let _ = std::fs::write(store, text);
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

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
    extension_apps(&mut apps);
    chocolatey_apps(&mut apps);
    // Some entries never name their uninstaller; the app's own folder usually has one.
    for app in apps.iter_mut() {
        if app.uninstall_string.is_none() && app.quiet_uninstall_string.is_none() {
            if let Some(found) = find_uninstaller(app.install_location.as_deref()) {
                app.uninstall_string = Some(found);
            }
        }
    }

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

/// Browser extensions, which no uninstall registry mentions.
#[cfg(windows)]
fn extension_apps(out: &mut Vec<InstalledApp>) {
    use dfe_core::InstallScope;

    let mut roots: Vec<(&str, std::path::PathBuf)> = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let local = std::path::PathBuf::from(local);
        roots.push((
            "Chrome",
            local.join("Google").join("Chrome").join("User Data"),
        ));
        roots.push((
            "Edge",
            local.join("Microsoft").join("Edge").join("User Data"),
        ));
        roots.push((
            "Brave",
            local
                .join("BraveSoftware")
                .join("Brave-Browser")
                .join("User Data"),
        ));
    }

    for (browser, root) in roots {
        let mut seen: Vec<String> = Vec::new();
        for extension in chromium_extensions(&root) {
            if seen.contains(&extension.id) {
                continue;
            }
            seen.push(extension.id.clone());
            out.push(InstalledApp {
                id: format!("extension:{browser}:{}", extension.id),
                name: format!("{} ({browser} extension)", extension.name),
                version: Some(extension.version).filter(|version| !version.is_empty()),
                publisher: Some(browser.to_string()),
                install_location: Some(extension.path),
                uninstall_string: None,
                quiet_uninstall_string: None,
                install_date: None,
                estimated_size: None,
                scope: InstallScope::User,
            });
        }
    }
}

#[cfg(windows)]
pub(crate) struct ExtensionRow {
    pub id: String,
    pub name: String,
    pub version: String,
    pub path: String,
}

/// Extensions of every profile under a Chromium `User Data` folder.
#[cfg(windows)]
fn chromium_extensions(user_data: &std::path::Path) -> Vec<ExtensionRow> {
    let mut found = Vec::new();
    let Ok(profiles) = std::fs::read_dir(user_data) else {
        return found;
    };
    for profile in profiles.flatten() {
        let profile_path = profile.path();
        if !profile_path.is_dir() {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(profile_path.join("Extensions")) else {
            continue;
        };
        for extension in entries.flatten() {
            if !extension.path().is_dir() {
                continue;
            }
            let id = extension.file_name().to_string_lossy().to_string();
            let Some(version_dir) = newest_version(&extension.path()) else {
                continue;
            };
            let Ok(manifest) = std::fs::read_to_string(version_dir.join("manifest.json")) else {
                continue;
            };
            let mut name = json_string(&manifest, "name").unwrap_or_else(|| id.clone());
            if name.starts_with("__MSG_") {
                // The real name is behind an i18n resource.
                name = id.clone();
            }
            let version = json_string(&manifest, "version").unwrap_or_default();
            found.push(ExtensionRow {
                id,
                name,
                version,
                path: version_dir.to_string_lossy().to_string(),
            });
        }
    }
    found
}

/// The highest version folder, by plain numeric comparison of its parts.
#[cfg(windows)]
fn newest_version(folder: &std::path::Path) -> Option<std::path::PathBuf> {
    let entries = std::fs::read_dir(folder).ok()?;
    let mut best: Option<(Vec<u64>, std::path::PathBuf)> = None;
    for entry in entries.flatten() {
        if !entry.path().is_dir() {
            continue;
        }
        let parts: Vec<u64> = entry
            .file_name()
            .to_string_lossy()
            .split('.')
            .map(|part| part.parse().unwrap_or(0))
            .collect();
        if best.as_ref().map(|(current, _)| parts > *current).unwrap_or(true) {
            best = Some((parts, entry.path()));
        }
    }
    best.map(|(_, path)| path)
}

/// First string value for `key` in a small JSON document.
#[cfg(windows)]
fn json_string(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    let rest = rest[rest.find(':')? + 1..].trim_start();
    let chars = rest.strip_prefix('"')?.chars();
    let mut value = String::new();
    let mut escaped = false;
    for character in chars {
        if escaped {
            value.push(character);
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => return Some(value),
            other => value.push(other),
        }
    }
    None
}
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
    use super::{chromium_extensions, normalize_folder, parse_store_line, unregistered_in};

    #[test]
    fn chromium_extensions_are_found_with_their_newest_version() {
        let root = std::env::temp_dir().join(format!("dfe-ext-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let profile = root.join("Default").join("Extensions").join("abcdef");
        std::fs::create_dir_all(profile.join("1.0.0")).unwrap();
        std::fs::create_dir_all(profile.join("2.1.0")).unwrap();
        std::fs::write(
            profile.join("2.1.0").join("manifest.json"),
            r#"{ "name": "Ad Blocker", "version": "2.1.0" }"#,
        )
        .unwrap();

        let found = chromium_extensions(&root);

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Ad Blocker");
        assert_eq!(found[0].version, "2.1.0");
        assert!(found[0].path.ends_with("2.1.0"));
        std::fs::remove_dir_all(&root).unwrap();
    }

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

#[cfg(test)]
mod size_tests {
    use super::measure_app_sizes_in;

    fn app(location: &str) -> dfe_core::InstalledApp {
        dfe_core::InstalledApp {
            id: "test".to_string(),
            name: "Test".to_string(),
            version: None,
            publisher: None,
            install_location: Some(location.to_string()),
            uninstall_string: None,
            quiet_uninstall_string: None,
            install_date: None,
            estimated_size: None,
            scope: dfe_core::InstallScope::User,
        }
    }

    #[test]
    fn measured_sizes_are_remembered() {
        let root = std::env::temp_dir().join(format!("dfe-sizes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let app_dir = root.join("app");
        std::fs::create_dir_all(&app_dir).unwrap();
        std::fs::write(app_dir.join("a.bin"), vec![0u8; 100]).unwrap();
        let store = root.join("sizes.txt");
        let entry = app(&app_dir.to_string_lossy());

        let first = measure_app_sizes_in(&store, std::slice::from_ref(&entry));
        assert_eq!(first[0].1, 100);

        // A second run answers from the store, even though the folder changed.
        std::fs::write(app_dir.join("b.bin"), vec![0u8; 50]).unwrap();
        let second = measure_app_sizes_in(&store, std::slice::from_ref(&entry));
        assert_eq!(second[0].1, 100);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[cfg(test)]
mod uninstaller_tests {
    use super::find_uninstaller;

    #[test]
    fn an_unnamed_uninstaller_is_found_in_the_folder() {
        let root = std::env::temp_dir().join(format!("dfe-unins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("app.exe"), b"x").unwrap();
        std::fs::write(root.join("unins000.exe"), b"x").unwrap();

        let found = find_uninstaller(Some(&root.to_string_lossy())).unwrap();
        assert!(found.ends_with("unins000.exe"));
        assert!(find_uninstaller(Some(r"C:\does-not-exist")).is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[cfg(test)]
mod xml_tests {
    use super::xml_tag;

    #[test]
    fn xml_tags_are_read() {
        let text = "<package><id>Foo.Bar</id><version>1.2.3</version><title></title></package>";
        assert_eq!(xml_tag(text, "id"), Some("Foo.Bar".to_string()));
        assert_eq!(xml_tag(text, "version"), Some("1.2.3".to_string()));
        assert_eq!(xml_tag(text, "title"), None);
        assert_eq!(xml_tag(text, "missing"), None);
    }
}
