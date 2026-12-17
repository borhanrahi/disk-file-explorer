//! Heuristic leftover scan for the uninstaller.
//!
//! Given an installed app, look at the places installers usually touch - the
//! declared install location, the per-user AppData trees, ProgramData and
//! Program Files - plus matching registry keys. Every hit carries a confidence
//! score so the UI can rank "definitely this app" above "maybe this app".

use std::collections::HashSet;
use std::path::PathBuf;

use dfe_core::{InstalledApp, Leftover, LeftoverKind, LeftoverReport};

/// Words that say nothing about which app a folder belongs to.
const NOISE: [&str; 14] = [
    "the",
    "and",
    "for",
    "with",
    "microsoft",
    "corporation",
    "corp",
    "inc",
    "ltd",
    "llc",
    "gmbh",
    "software",
    "update",
    "runtime",
];

pub fn scan_leftovers(app: &InstalledApp) -> LeftoverReport {
    let tokens = tokens(app);
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    file_candidates(app, &tokens, &mut items, &mut seen);
    registry_candidates(&tokens, &mut items, &mut seen);
    items.sort_by(|a, b| {
        b.confidence
            .cmp(&a.confidence)
            .then_with(|| b.size.cmp(&a.size))
            .then_with(|| a.path.cmp(&b.path))
    });
    let total_size = items.iter().map(|item| item.size).sum();
    LeftoverReport {
        app_id: app.id.clone(),
        app_name: app.name.clone(),
        items,
        total_size,
    }
}

fn tokens(app: &InstalledApp) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    let mut push = |word: &str| {
        let word = word
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        if word.len() >= 3 && !NOISE.contains(&word.as_str()) && !tokens.contains(&word) {
            tokens.push(word);
        }
    };
    for word in app.name.split_whitespace() {
        push(word);
    }
    if let Some(publisher) = &app.publisher {
        if let Some(word) = publisher.split_whitespace().next() {
            push(word);
        }
    }
    tokens.truncate(4);
    tokens
}

fn file_candidates(
    app: &InstalledApp,
    tokens: &[String],
    items: &mut Vec<Leftover>,
    seen: &mut HashSet<String>,
) {
    let mut candidates: Vec<(PathBuf, u8, &'static str)> = Vec::new();
    if let Some(location) = &app.install_location {
        candidates.push((PathBuf::from(location), 97, "declared install location"));
    }
    // Most installers register no install location but do name their
    // uninstaller: the folder it sits in is the app's own.
    if let Some(command) = app.uninstall_command(false) {
        if let Some((program, _)) = dfe_core::split_uninstall_command(&command) {
            let program = std::path::Path::new(&program);
            if let Some(folder) = program.parent().filter(|parent| parent.is_absolute()) {
                candidates.push((folder.to_path_buf(), 92, "uninstaller folder"));
            }
        }
    }
    for (variable, reason, confidence) in [
        ("LOCALAPPDATA", "LocalAppData folder", 70u8),
        ("APPDATA", "Roaming AppData folder", 70),
        ("PROGRAMDATA", "ProgramData folder", 66),
        ("PROGRAMFILES", "Program Files folder", 68),
        ("PROGRAMFILES(X86)", "Program Files folder", 68),
    ] {
        let Ok(root) = std::env::var(variable) else {
            continue;
        };
        for token in tokens {
            candidates.push((PathBuf::from(&root).join(token), confidence, reason));
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        for token in tokens {
            candidates.push((
                PathBuf::from(&local).join("Programs").join(token),
                78,
                "per-user install folder",
            ));
        }
    }

    for (path, confidence, reason) in candidates {
        if !path.exists() {
            continue;
        }
        let key = path.to_string_lossy().to_lowercase();
        if !seen.insert(key) {
            continue;
        }
        let size = crate::scan::scan(&path.to_string_lossy()).total;
        items.push(Leftover {
            path: path.to_string_lossy().to_string(),
            kind: LeftoverKind::File,
            size,
            confidence,
            reason: reason.to_string(),
        });
    }

    // One level under the app-data roots, where installers keep folders that
    // are named after the app but not exactly: "notepad-desktop-updater".
    for (variable, confidence, reason) in [
        ("LOCALAPPDATA", 55u8, "name matches the app"),
        ("APPDATA", 56, "name matches the app"),
        ("PROGRAMDATA", 54, "name matches the app"),
    ] {
        let Ok(root) = std::env::var(variable) else {
            continue;
        };
        matched_children(
            std::path::Path::new(&root),
            tokens,
            confidence,
            reason,
            items,
            seen,
        );
    }
}

/// Children of `root` whose name contains one of the app's words. A weak
/// match on purpose: it is what the Advanced scan adds, never pre-selected.
fn matched_children(
    root: &std::path::Path,
    tokens: &[String],
    confidence: u8,
    reason: &'static str,
    items: &mut Vec<Leftover>,
    seen: &mut HashSet<String>,
) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if !tokens.iter().any(|token| name.contains(token.as_str())) {
            continue;
        }
        let path = entry.path();
        let key = path.to_string_lossy().to_lowercase();
        if !seen.insert(key) {
            continue;
        }
        let size = crate::scan::scan(&path.to_string_lossy()).total;
        items.push(Leftover {
            path: path.to_string_lossy().to_string(),
            kind: LeftoverKind::File,
            size,
            confidence,
            reason: reason.to_string(),
        });
    }
}

#[cfg(windows)]
fn registry_candidates(tokens: &[String], items: &mut Vec<Leftover>, seen: &mut HashSet<String>) {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};

    let roots = [
        (RegKey::predef(HKEY_CURRENT_USER), "HKCU", "Software"),
        (RegKey::predef(HKEY_LOCAL_MACHINE), "HKLM", "Software"),
        (
            RegKey::predef(HKEY_LOCAL_MACHINE),
            "HKLM",
            r"Software\WOW6432Node",
        ),
    ];
    for (root, hive, subkey) in roots {
        let Ok(key) = root.open_subkey_with_flags(subkey, KEY_READ) else {
            continue;
        };
        for name in key.enum_keys().flatten() {
            let lower = name.to_lowercase();
            let Some(token) = tokens.iter().find(|token| lower.contains(token.as_str())) else {
                continue;
            };
            let path = format!("{hive}\\{subkey}\\{name}");
            if !seen.insert(path.to_lowercase()) {
                continue;
            }
            let confidence = if lower == *token { 82 } else { 62 };
            items.push(Leftover {
                path,
                kind: LeftoverKind::Registry,
                size: 0,
                confidence,
                reason: format!("registry key matches “{token}”"),
            });
        }
    }
}

#[cfg(not(windows))]
fn registry_candidates(_tokens: &[String], _items: &mut Vec<Leftover>, _seen: &mut HashSet<String>) {}

/// Remove one registry key tree. Only accepts keys this scanner produced
/// (`HKCU\...` or `HKLM\...`).
#[cfg(windows)]
pub fn delete_registry_key(path: &str) -> Result<(), String> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS};

    let (hive, rest) = if let Some(rest) = path.strip_prefix("HKCU\\") {
        (RegKey::predef(HKEY_CURRENT_USER), rest)
    } else if let Some(rest) = path.strip_prefix("HKLM\\") {
        (RegKey::predef(HKEY_LOCAL_MACHINE), rest)
    } else {
        return Err(format!("Unknown registry hive in {path}"));
    };
    let (parent, name) = rest
        .rsplit_once('\\')
        .ok_or_else(|| format!("Invalid registry key {path}"))?;
    let key = hive
        .open_subkey_with_flags(parent, KEY_ALL_ACCESS)
        .map_err(|error| error.to_string())?;
    key.delete_subkey_all(name).map_err(|error| error.to_string())
}

#[cfg(not(windows))]
pub fn delete_registry_key(_path: &str) -> Result<(), String> {
    Err("Registry cleanup is Windows-only".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, publisher: Option<&str>, install_location: Option<String>) -> InstalledApp {
        InstalledApp {
            id: "test".into(),
            name: name.into(),
            version: None,
            publisher: publisher.map(str::to_string),
            install_location,
            uninstall_string: None,
            quiet_uninstall_string: None,
            install_date: None,
            estimated_size: None,
            scope: dfe_core::InstallScope::User,
        }
    }

    #[test]
    fn tokens_drop_noise_and_duplicates() {
        let tokens = tokens(&app(
            "Microsoft Visual Studio Code",
            Some("Microsoft Corporation"),
            None,
        ));
        assert_eq!(tokens, vec!["visual", "studio", "code"]);
    }

    #[test]
    fn the_uninstaller_folder_is_an_anchor() {
        let dir = std::env::temp_dir().join(format!("dfe-anchor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut probe = app("Unrelated Name", None, None);
        probe.uninstall_string = Some(format!(
            "\"{}\\Uninstall Probe.exe\" /S",
            dir.to_string_lossy()
        ));
        let report = scan_leftovers(&probe);
        assert!(report.items.iter().any(|item| {
            item.path.eq_ignore_ascii_case(&dir.to_string_lossy())
                && item.confidence >= 90
                && item.reason.contains("uninstaller")
        }));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn name_matched_children_are_weak_matches() {
        let root = std::env::temp_dir().join(format!("dfe-children-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("notepad-desktop-updater")).unwrap();
        std::fs::create_dir_all(root.join("something-else")).unwrap();
        let mut items = Vec::new();
        let mut seen = HashSet::new();
        matched_children(
            &root,
            &["notepad".to_string()],
            55,
            "name matches the app",
            &mut items,
            &mut seen,
        );
        assert_eq!(items.len(), 1);
        assert!(items[0].path.contains("notepad-desktop-updater"));
        assert_eq!(items[0].confidence, 55);
        assert_eq!(items[0].tier(), dfe_core::LeftoverTier::Possible);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn declared_install_location_is_found() {
        let dir = std::env::temp_dir().join(format!("dfe-leftover-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("bin").join("app.exe"), b"12345").unwrap();
        let report = scan_leftovers(&app(
            "DfeLeftoverProbe",
            None,
            Some(dir.to_string_lossy().to_string()),
        ));
        let path = dir.to_string_lossy();
        assert!(report.items.iter().any(|item| {
            item.path.eq_ignore_ascii_case(&path)
                && item.size == 5
                && item.confidence >= 90
                && item.kind == LeftoverKind::File
        }));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
