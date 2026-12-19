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
            display_icon: None,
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
/// The Uninstall registry key behind a row, when it came from the registry.
/// Its id already is the full key path with the hive.
pub fn uninstall_registry_key(app: &InstalledApp) -> Option<String> {
    let is_registry = app.id.starts_with("HKLM\\") || app.id.starts_with("HKCU\\");
    is_registry.then(|| app.id.clone())
}

/// Cheap check used while a vendor uninstaller runs: is this app still listed?
#[cfg(windows)]
pub fn app_is_registered(app: &InstalledApp) -> bool {
    if let Some(key) = uninstall_registry_key(app) {
        return registry_key_exists(&key);
    }
    app.install_location
        .as_deref()
        .map(|location| !location.trim().is_empty() && std::path::Path::new(location).exists())
        .unwrap_or(false)
}

#[cfg(windows)]
fn registry_key_exists(key: &str) -> bool {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    if let Some(path) = key.strip_prefix("HKLM\\") {
        RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey(path)
            .is_ok()
    } else if let Some(path) = key.strip_prefix("HKCU\\") {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(path)
            .is_ok()
    } else {
        false
    }
}

#[cfg(not(windows))]
pub fn app_is_registered(app: &InstalledApp) -> bool {
    app.install_location
        .as_deref()
        .map(std::path::Path::new)
        .map(std::path::Path::exists)
        .unwrap_or(false)
}

/// Run an app's uninstall command. Windows may demand administrator rights
/// (error 740): relaunch it elevated, the way Add/Remove Programs would.
#[cfg(windows)]
pub fn run_uninstaller(command: &str) -> bool {    let Some((program, args)) = dfe_core::split_uninstall_command(command) else {
        return false;
    };
    match std::process::Command::new(&program).args(&args).status() {
        Ok(status) => status.success(),
        Err(error) if error.raw_os_error() == Some(740) => crate::run_elevated(&program, &args),
        // A command with %variables% needs cmd to expand them.
        Err(_) if command.contains('%') => std::process::Command::new("cmd")
            .arg("/C")
            .arg(command)
            .status()
            .map(|status| status.success())
            .unwrap_or(false),
        Err(_) => false,
    }
}

#[cfg(not(windows))]
pub fn run_uninstaller(_command: &str) -> bool {
    false
}

/// Look in an install folder for an uninstaller the registry forgot to name.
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
        "HKLM",
        UNINSTALL,
        InstallScope::Machine,
        &mut apps,
    );
    read_key(
        RegKey::predef(HKEY_LOCAL_MACHINE),
        "HKLM",
        UNINSTALL_32,
        InstallScope::Machine,
        &mut apps,
    );
    read_key(
        RegKey::predef(HKEY_CURRENT_USER),
        "HKCU",
        UNINSTALL,
        InstallScope::User,
        &mut apps,
    );
    read_key(
        RegKey::predef(HKEY_CURRENT_USER),
        "HKCU",
        UNINSTALL_32,
        InstallScope::User,
        &mut apps,
    );
    store_apps(&mut apps);
    unregistered_apps(&mut apps);
    chocolatey_apps(&mut apps);
    apps.extend(crate::games::game_apps());
    // Some entries never name their uninstaller; the app's own folder usually has one.
    for app in apps.iter_mut() {
        if app.uninstall_string.is_none() && app.quiet_uninstall_string.is_none() {
            if let Some(found) = find_uninstaller(app.install_location.as_deref()) {
                app.uninstall_string = Some(found);
            }
        }
        infer_install_location(app);
        refine_scope(app);
    }

    sort_for_merge(&mut apps);
    merge_duplicates(apps)
}

/// Many installers leave InstallLocation empty but run their uninstaller from
/// the app's own folder ("...\Programs\NotePad\Uninstall NotePad.exe"). Without
/// this the row says "not declared" and a per-user install looks machine-wide.
#[cfg(windows)]
fn infer_install_location(app: &mut InstalledApp) {
    if app
        .install_location
        .as_deref()
        .map(|location| !location.trim().is_empty())
        .unwrap_or(false)
    {
        return;
    }
    let Some(command) = app
        .uninstall_string
        .as_deref()
        .or(app.quiet_uninstall_string.as_deref())
    else {
        return;
    };
    let Some(folder) = uninstaller_folder(command) else {
        return;
    };
    if !folder.exists() || !holds_executable(&folder) {
        return;
    }
    let lower = folder.to_string_lossy().to_lowercase();
    let windir = std::env::var("WINDIR")
        .unwrap_or_else(|_| "C:\\Windows".to_string())
        .to_lowercase();
    if lower.starts_with(&windir)
        || lower.contains("\\temp\\")
        || lower.contains("installshield installation information")
    {
        return;
    }
    app.install_location = Some(folder.to_string_lossy().to_string());
}

/// A per-user install under the user profile is a User app even when an old
/// machine key also exists; a Program Files install is machine-wide.
#[cfg(windows)]
fn refine_scope(app: &mut InstalledApp) {
    let Some(location) = app.install_location.as_deref() else {
        return;
    };
    let lower = location.trim_end_matches(['\\', '/']).to_lowercase();
    for variable in ["LOCALAPPDATA", "APPDATA", "USERPROFILE"] {
        let Ok(root) = std::env::var(variable) else {
            continue;
        };
        let root = root.trim_end_matches(['\\', '/']).to_lowercase();
        if !root.is_empty() && lower.starts_with(&root) {
            app.scope = dfe_core::InstallScope::User;
            return;
        }
    }
    for variable in ["PROGRAMFILES", "PROGRAMFILES(X86)", "PROGRAMDATA"] {
        let Ok(root) = std::env::var(variable) else {
            continue;
        };
        let root = root.trim_end_matches(['\\', '/']).to_lowercase();
        if !root.is_empty() && lower.starts_with(&root) {
            app.scope = dfe_core::InstallScope::Machine;
            return;
        }
    }
}

/// Live entries first, so a working per-user registration wins over a stale
/// machine one; between two live entries, machine-wide stays first.
fn sort_for_merge(apps: &mut [InstalledApp]) {
    apps.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| entry_rank(b).cmp(&entry_rank(a)))
    });
}

fn entry_rank(app: &InstalledApp) -> (bool, bool) {
    (
        entry_is_live(app),
        app.scope == dfe_core::InstallScope::Machine,
    )
}

fn entry_is_live(app: &InstalledApp) -> bool {
    if let Some(command) = app
        .uninstall_string
        .as_deref()
        .or(app.quiet_uninstall_string.as_deref())
    {
        if let Some((program, _)) = dfe_core::split_uninstall_command(command) {
            let program = std::path::Path::new(&program);
            if program.is_absolute() && program.exists() {
                return true;
            }
        }
    }
    app.install_location
        .as_deref()
        .map(|location| !location.trim().is_empty() && std::path::Path::new(location).exists())
        .unwrap_or(false)
}

/// One row per app: the same program is often registered in both hives, in
/// both views, or once with and once without a version.
fn merge_duplicates(apps: Vec<InstalledApp>) -> Vec<InstalledApp> {
    let mut out: Vec<InstalledApp> = Vec::new();
    for app in apps {
        if let Some(existing) = out.iter_mut().find(|other| same_app(other, &app)) {
            merge_into(existing, app);
        } else {
            out.push(app);
        }
    }
    out
}

fn same_app(a: &InstalledApp, b: &InstalledApp) -> bool {
    if !a.name.eq_ignore_ascii_case(&b.name) {
        return false;
    }
    match (&a.version, &b.version) {
        (Some(left), Some(right)) => left == right,
        // A missing version is the same app, just less informed.
        _ => true,
    }
}

fn merge_into(into: &mut InstalledApp, from: InstalledApp) {
    if into.version.is_none() {
        into.version = from.version;
    }
    if into.publisher.is_none() {
        into.publisher = from.publisher;
    }
    if into.install_location.is_none() {
        into.install_location = from.install_location;
    }
    if into.uninstall_string.is_none() {
        into.uninstall_string = from.uninstall_string;
    }
    if into.quiet_uninstall_string.is_none() {
        into.quiet_uninstall_string = from.quiet_uninstall_string;
    }
    if into.install_date.is_none() {
        into.install_date = from.install_date;
    }
    into.estimated_size = into.estimated_size.max(from.estimated_size);
}

/// Program folders under Program Files that no registry entry claims. They are
/// what an uninstaller that forgot its registry entry leaves behind.
#[cfg(windows)]
fn unregistered_apps(out: &mut Vec<InstalledApp>) {
    use dfe_core::InstallScope;

    // A registry entry often leaves InstallLocation empty but still points its
    // uninstall command into the app's folder: count that folder as claimed.
    let mut claimed: Vec<String> = Vec::new();
    for app in out.iter() {
        if let Some(location) = app.install_location.as_deref() {
            claimed.push(normalize_folder(location));
        }
        for command in [app.uninstall_string.as_deref(), app.quiet_uninstall_string.as_deref()]
            .into_iter()
            .flatten()
        {
            if let Some(folder) = uninstaller_folder(command) {
                claimed.push(normalize_folder(&folder.to_string_lossy()));
            }
        }
    }
    let registered_names: Vec<String> = out.iter().map(|app| app.name.clone()).collect();
    let mut roots: Vec<std::path::PathBuf> = Vec::new();
    for variable in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(path) = std::env::var_os(variable) {
            roots.push(std::path::PathBuf::from(path));
        }
    }
    if let Some(base) = std::env::var_os("LOCALAPPDATA") {
        roots.push(std::path::PathBuf::from(base).join("Programs"));
    }

    for (path, name) in unregistered_in(&roots, &claimed, &registered_names) {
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
            display_icon: None,
            scope: InstallScope::Machine,
        });
    }
}

#[cfg(windows)]
fn unregistered_in(
    roots: &[std::path::PathBuf],
    claimed: &[String],
    registered_names: &[String],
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
            if name.is_empty() {
                continue;
            }
            // "NotePad" is the same app as a registered "NotePad 3.3.0".
            if registered_names
                .iter()
                .any(|registered| name_matches_folder(&name, registered))
            {
                continue;
            }
            found.push((path.to_string_lossy().to_string(), name));
        }
    }
    found
}

/// Whether a folder name is the start of a registered display name, at a word
/// boundary: "NotePad" matches "NotePad 3.3.0", but not "NotePadTool".
#[cfg(windows)]
fn name_matches_folder(folder: &str, registered: &str) -> bool {
    let folder = folder.trim().to_lowercase();
    let registered = registered.trim().to_lowercase();
    if folder.is_empty() || !registered.starts_with(&folder) {
        return false;
    }
    match registered.as_bytes().get(folder.len()) {
        None => true,
        Some(next) => !next.is_ascii_alphanumeric(),
    }
}

/// The folder an uninstall command's executable lives in. Handles quoted
/// commands and unquoted ones with spaces before the `.exe`.
#[cfg(windows)]
fn uninstaller_folder(command: &str) -> Option<std::path::PathBuf> {
    let command = command.trim();
    let exe = if let Some(rest) = command.strip_prefix('"') {
        rest.split('"').next()?
    } else {
        let lower = command.to_ascii_lowercase();
        let index = lower.find(".exe")?;
        &command[..index + 4]
    };
    let parent = std::path::Path::new(exe).parent()?;
    // "MsiExec.exe /X{...}" only names the executable.
    parent.is_absolute().then(|| parent.to_path_buf())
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
        display_icon: None,
        scope: InstallScope::User,
    })
}

#[cfg(windows)]
fn read_key(
    root: winreg::RegKey,
    hive: &str,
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
            id: format!("{hive}\\{path}\\{id}"),
            name: name.to_string(),
            version: clean(app.get_value("DisplayVersion").ok()),
            publisher: clean(app.get_value("Publisher").ok()),
            install_location: clean_path(app.get_value("InstallLocation").ok()),
            uninstall_string: clean(app.get_value("UninstallString").ok()),
            quiet_uninstall_string: clean(app.get_value("QuietUninstallString").ok()),
            install_date: clean(app.get_value("InstallDate").ok()),
            estimated_size: estimated_size.map(|kb| u64::from(kb) * 1024),
            display_icon: clean(app.get_value("DisplayIcon").ok()),
            scope,
        });
    }
}

#[cfg(not(windows))]
pub fn installed_apps() -> Vec<InstalledApp> {
    Vec::new()
}

/// The inventory saved by the last full read, for an instant first paint.
pub fn cached_installed_apps() -> Option<Vec<InstalledApp>> {
    let path = crate::data_dir()?.join("apps-cache.json");
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// Keep the inventory for the next launch; written atomically.
pub fn save_installed_apps(apps: &[InstalledApp]) {
    let Some(dir) = crate::data_dir() else {
        return;
    };
    let Ok(text) = serde_json::to_string(apps) else {
        return;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join("apps-cache.json");
    let temp = path.with_extension("json.tmp");
    if std::fs::write(&temp, text).is_ok() {
        let _ = std::fs::rename(&temp, &path);
    }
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
            &[],
        );

        assert_eq!(found.len(), 1);
        assert!(found[0].1.contains("Forgotten App"));

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_folder_named_like_a_versioned_entry_is_not_listed() {
        let root = std::env::temp_dir().join(format!("dfe-notepad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let folder = root.join("NotePad");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("NotePad.exe"), b"x").unwrap();

        let found = unregistered_in(
            std::slice::from_ref(&root),
            &[],
            &["NotePad 3.3.0".to_string()],
        );

        assert!(found.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_uninstall_command_claims_its_folder() {
        use super::uninstaller_folder;

        let quoted = r#""C:\Users\Borhan-PC\AppData\Local\Programs\NotePad\Uninstall NotePad.exe" /currentuser"#;
        assert_eq!(
            uninstaller_folder(quoted),
            Some(std::path::PathBuf::from(
                r"C:\Users\Borhan-PC\AppData\Local\Programs\NotePad"
            ))
        );
        assert_eq!(
            uninstaller_folder(r"C:\Program Files\Foo\unins000.exe /S"),
            Some(std::path::PathBuf::from(r"C:\Program Files\Foo"))
        );
        assert_eq!(uninstaller_folder("MsiExec.exe /X{1234}"), None);
        assert_eq!(uninstaller_folder(r"msiexec.exe /i product.msi"), None);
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
            display_icon: None,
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

#[cfg(test)]
mod merge_tests {
    use dfe_core::{InstallScope, InstalledApp};

    fn app(id: &str, name: &str, version: Option<&str>) -> InstalledApp {
        InstalledApp {
            id: id.to_string(),
            name: name.to_string(),
            version: version.map(str::to_string),
            publisher: None,
            install_location: None,
            uninstall_string: None,
            quiet_uninstall_string: None,
            install_date: None,
            estimated_size: None,
            display_icon: None,
            scope: InstallScope::Machine,
        }
    }

    #[test]
    fn a_live_user_entry_beats_a_dead_machine_key() {
        let dir = std::env::temp_dir().join(format!("dfe-merge-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut dead = app("HKLM\\x\\NotePad", "NotePad", Some("3.3.0"));
        dead.install_location = Some("Z:\\definitely-missing\\NotePad".to_string());
        let mut live = app("HKCU\\x\\NotePad", "NotePad", Some("3.3.0"));
        live.install_location = Some(dir.to_string_lossy().to_string());
        live.scope = InstallScope::User;

        let mut apps = vec![dead, live];
        super::sort_for_merge(&mut apps);
        let merged = super::merge_duplicates(apps);

        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].id, "HKCU\\x\\NotePad");
        assert_eq!(merged[0].scope, InstallScope::User);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn the_uninstaller_folder_fills_an_empty_install_location() {
        let Ok(base) = std::env::var("LOCALAPPDATA") else {
            return;
        };
        let dir = std::path::PathBuf::from(base)
            .join("dfe-tests")
            .join(format!("infer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Uninstall Foo.exe");
        std::fs::write(&exe, b"x").unwrap();
        let mut entry = app("HKCU\\x\\Foo", "Foo", None);
        entry.uninstall_string = Some(format!("\"{}\" /currentuser", exe.display()));

        super::infer_install_location(&mut entry);

        assert_eq!(
            entry.install_location.as_deref(),
            Some(dir.to_string_lossy().as_ref())
        );
        super::refine_scope(&mut entry);
        assert_eq!(entry.scope, InstallScope::User);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_same_app_from_two_hives_merges_into_one_row() {
        let mut machine = app("HKLM\\x\\NotePad", "NotePad", None);
        machine.estimated_size = Some(100);
        let mut user = app("HKCU\\x\\NotePad", "NotePad", Some("3.3.0"));
        user.uninstall_string = Some("uninstall.exe".to_string());
        user.estimated_size = Some(200);

        let merged = super::merge_duplicates(vec![machine, user]);

        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].version.as_deref(), Some("3.3.0"));
        assert!(merged[0].uninstall_string.is_some());
        assert_eq!(merged[0].estimated_size, Some(200));
    }

    #[test]
    fn different_versions_stay_separate_rows() {
        let merged = super::merge_duplicates(vec![
            app("a", "Python", Some("3.11")),
            app("b", "Python", Some("3.12")),
        ]);
        assert_eq!(merged.len(), 2);
    }
}
