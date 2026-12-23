//! Heuristic leftover scan for the uninstaller.
//!
//! Given an installed app, look at the places installers usually touch - the
//! declared install location, the per-user AppData trees, ProgramData and
//! Program Files - plus matching registry keys. Every hit carries a confidence
//! score so the UI can rank "definitely this app" above "maybe this app".

use std::collections::HashSet;
use std::path::PathBuf;

use dfe_core::{InstalledApp, Leftover, LeftoverKind, LeftoverReport};

use crate::install_trace_file::{
    TraceFindings, scanner_registry_path, task_file_path, trace_findings_for_app,
};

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
    let findings = trace_findings_for_app(app);
    scan_leftovers_with_trace(app, findings.as_ref())
}

fn scan_leftovers_with_trace(
    app: &InstalledApp,
    findings: Option<&TraceFindings>,
) -> LeftoverReport {
    let tokens = tokens(app);
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    file_candidates(app, &tokens, &mut items, &mut seen);
    registry_candidates(&tokens, &mut items, &mut seen);
    if let Some(findings) = findings {
        trace_candidates(app, &tokens, findings, &mut items, &mut seen);
    }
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

/// Folders that belong to the program itself, not just named after it.
fn anchor_dirs(app: &InstalledApp) -> Vec<String> {
    let mut dirs = Vec::new();
    if let Some(location) = app.install_location.as_deref() {
        let trimmed = location.trim().trim_end_matches(['\\', '/']).to_lowercase();
        if !trimmed.is_empty() {
            dirs.push(trimmed);
        }
    }
    if let Some(command) = app.uninstall_command(false)
        && let Some((program, _)) = dfe_core::split_uninstall_command(&command)
        && let Some(folder) = std::path::Path::new(&program)
            .parent()
            .filter(|parent| parent.is_absolute())
    {
        let trimmed = folder
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_lowercase();
        if !trimmed.is_empty() && !dirs.contains(&trimmed) {
            dirs.push(trimmed);
        }
    }
    dirs
}

fn under_anchor(path: &str, anchors: &[String]) -> bool {
    let lower = path.trim_end_matches(['\\', '/']).to_lowercase();
    anchors.iter().any(|anchor| {
        lower == *anchor
            || lower
                .strip_prefix(anchor.as_str())
                .is_some_and(|rest| rest.starts_with('\\') || rest.starts_with('/'))
    })
}

fn own_registry_key(app: &InstalledApp) -> String {
    let lower = app.id.to_lowercase();
    lower
        .strip_prefix("hklm:\\")
        .map(|rest| format!("hklm\\{rest}"))
        .or_else(|| {
            lower
                .strip_prefix("hkcu:\\")
                .map(|rest| format!("hkcu\\{rest}"))
        })
        .unwrap_or(lower)
}

/// What an install trace lists that is still on the machine. A trace
/// recorded here is certain; an imported trace may come from another PC, so
/// it is rated on the scan's own evidence and never upgraded to certain.
fn trace_candidates(
    app: &InstalledApp,
    tokens: &[String],
    findings: &TraceFindings,
    items: &mut Vec<Leftover>,
    seen: &mut HashSet<String>,
) {
    let imported = findings.imported;
    let anchors = anchor_dirs(app);
    let own_key = own_registry_key(app);
    let name_matches = |text: &str| {
        let lower = text.to_lowercase();
        tokens.iter().any(|token| lower.contains(token.as_str()))
    };

    let push = |path: String,
                kind: LeftoverKind,
                size: u64,
                anchored: bool,
                name_hit: bool,
                items: &mut Vec<Leftover>,
                seen: &mut HashSet<String>| {
        let key = path.to_lowercase();
        if let Some(existing) = items
            .iter_mut()
            .find(|item| item.path.to_lowercase() == key)
        {
            if !imported && existing.confidence < 96 {
                existing.confidence = 96;
                existing.reason = "recorded when this app was installed".to_string();
            }
            return;
        }
        if !seen.insert(key) {
            return;
        }
        let (confidence, reason) = if !imported {
            (96, "recorded when this app was installed")
        } else if anchored {
            (
                89,
                "inside this program's own folders (imported install trace)",
            )
        } else if name_hit {
            (65, "name matches the app (imported install trace)")
        } else {
            (45, "listed in an imported install trace")
        };
        items.push(Leftover {
            path,
            kind,
            size,
            confidence,
            reason: reason.to_string(),
        });
    };

    for file in &findings.files {
        let anchored = under_anchor(&file.path, &anchors);
        let name_hit = name_matches(&file.path);
        push(
            file.path.clone(),
            LeftoverKind::File,
            file.size_bytes,
            anchored,
            name_hit,
            items,
            seen,
        );
    }
    for entry in &findings.registry {
        // Our cleanup removes whole registry keys; a value entry stays out so
        // selecting it cannot take the parent key (such as Run) with it.
        if entry.value_name.is_some() {
            continue;
        }
        let path = scanner_registry_path(&entry.path);
        let anchored = path.to_lowercase() == own_key;
        let name_hit = path.rsplit('\\').next().is_some_and(name_matches);
        push(
            path,
            LeftoverKind::Registry,
            0,
            anchored,
            name_hit,
            items,
            seen,
        );
    }
    for task in &findings.tasks {
        if let Some(path) = task_file_path(task) {
            let text = path.to_string_lossy().to_string();
            let name_hit = name_matches(&task.name);
            push(text, LeftoverKind::File, 0, false, name_hit, items, seen);
        }
    }
    for service in &findings.services {
        if service.name.is_empty() {
            continue;
        }
        let path = format!(
            "HKLM\\SYSTEM\\CurrentControlSet\\Services\\{}",
            service.name
        );
        let name_hit =
            name_matches(&service.name) || service.path_name.as_deref().is_some_and(name_matches);
        push(
            path,
            LeftoverKind::Registry,
            0,
            false,
            name_hit,
            items,
            seen,
        );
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
fn registry_candidates(
    _tokens: &[String],
    _items: &mut Vec<Leftover>,
    _seen: &mut HashSet<String>,
) {
}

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
    key.delete_subkey_all(name)
        .map_err(|error| error.to_string())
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
            display_icon: None,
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

    fn trace_findings(imported: bool) -> TraceFindings {
        TraceFindings {
            files: Vec::new(),
            registry: Vec::new(),
            tasks: Vec::new(),
            services: Vec::new(),
            imported,
        }
    }

    #[test]
    fn local_trace_findings_are_certain_and_deduplicated() {
        use crate::install_trace_file::{
            TraceFileFinding, TraceRegistryEntry, TraceService, TraceTask,
        };
        let dir = std::env::temp_dir().join(format!("dfe-trace-local-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut probe = app(
            "DfeTraceProbe",
            None,
            Some(dir.to_string_lossy().to_string()),
        );
        probe.id = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\DfeTraceProbe".into();
        let mut findings = trace_findings(false);
        findings.files.push(TraceFileFinding {
            path: dir.join("app.dll").to_string_lossy().to_string(),
            size_bytes: 12,
        });
        findings.registry.push(TraceRegistryEntry {
            path: r"HKEY_CURRENT_USER\Software\DfeTraceProbe".to_string(),
            value_name: None,
        });
        findings.registry.push(TraceRegistryEntry {
            path: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run".to_string(),
            value_name: Some("DfeTraceProbe".to_string()),
        });
        findings.tasks.push(TraceTask {
            name: "DfeTraceTask".to_string(),
            path: r"\Dfe\".to_string(),
        });
        findings.services.push(TraceService {
            name: "DfeTraceSvc".to_string(),
            path_name: Some(r"C:\Program Files\Dfe\svc.exe".to_string()),
        });

        let report = scan_leftovers_with_trace(&probe, Some(&findings));
        let file = report
            .items
            .iter()
            .find(|item| item.path.ends_with("app.dll"))
            .expect("trace file listed");
        assert_eq!(file.kind, LeftoverKind::File);
        assert!(file.confidence >= 90);
        assert_eq!(file.size, 12);
        let key = report
            .items
            .iter()
            .find(|item| {
                item.path
                    .eq_ignore_ascii_case(r"HKCU\Software\DfeTraceProbe")
            })
            .expect("trace registry key listed");
        assert_eq!(key.kind, LeftoverKind::Registry);
        assert!(key.confidence >= 90);
        assert!(
            !report
                .items
                .iter()
                .any(|item| item.path.to_lowercase().contains(r"\currentversion\run"))
        );
        let task = report
            .items
            .iter()
            .find(|item| item.path.ends_with(r"Dfe\DfeTraceTask"))
            .expect("trace task listed");
        assert_eq!(task.kind, LeftoverKind::File);
        assert!(task.confidence >= 90);
        let service = report
            .items
            .iter()
            .find(|item| item.path == r"HKLM\SYSTEM\CurrentControlSet\Services\DfeTraceSvc")
            .expect("trace service listed");
        assert_eq!(service.kind, LeftoverKind::Registry);
        assert!(service.confidence >= 90);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn imported_trace_findings_stay_below_certain_and_do_not_overwrite() {
        use crate::install_trace_file::{TraceFileFinding, TraceRegistryEntry, TraceTask};
        let dir = std::env::temp_dir().join(format!("dfe-trace-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("keep.bin"), b"12345").unwrap();
        let anchor = dir.to_string_lossy().to_string();
        let mut probe = app("DfeImportProbe", None, Some(anchor.clone()));
        probe.id =
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\DfeImportProbe".into();
        let mut findings = trace_findings(true);
        findings.files.push(TraceFileFinding {
            path: anchor.clone(),
            size_bytes: 7,
        });
        findings.files.push(TraceFileFinding {
            path: format!(r"{anchor}\dfeimportprobe-cache.dat"),
            size_bytes: 3,
        });
        findings.files.push(TraceFileFinding {
            path: r"C:\Unrelated\random.dat".to_string(),
            size_bytes: 1,
        });
        findings.registry.push(TraceRegistryEntry {
            path: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Uninstall\DfeImportProbe".to_string(),
            value_name: None,
        });
        findings.tasks.push(TraceTask {
            name: "UnrelatedTask".to_string(),
            path: r"\Vendor\".to_string(),
        });

        let report = scan_leftovers_with_trace(&probe, Some(&findings));
        let own_folder = report
            .items
            .iter()
            .find(|item| item.path.eq_ignore_ascii_case(&anchor))
            .expect("own folder listed");
        assert_eq!(own_folder.confidence, 97);
        assert_eq!(own_folder.reason, "declared install location");
        assert_eq!(own_folder.size, 5);

        let own_key = report
            .items
            .iter()
            .find(|item| {
                item.path.eq_ignore_ascii_case(
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\DfeImportProbe",
                )
            })
            .expect("own key listed");
        assert!(own_key.confidence >= 60 && own_key.confidence < 90);
        assert_eq!(own_key.tier(), dfe_core::LeftoverTier::Likely);

        let named = report
            .items
            .iter()
            .find(|item| item.path.ends_with("dfeimportprobe-cache.dat"))
            .expect("named file listed");
        assert!(named.confidence >= 60 && named.confidence < 90);

        let unknown = report
            .items
            .iter()
            .find(|item| item.path.eq_ignore_ascii_case(r"C:\Unrelated\random.dat"))
            .expect("unknown file listed");
        assert!(unknown.confidence < 60);
        assert_eq!(unknown.tier(), dfe_core::LeftoverTier::Possible);

        let task = report
            .items
            .iter()
            .find(|item| item.path.ends_with(r"Vendor\UnrelatedTask"))
            .expect("task listed");
        assert!(task.confidence < 60);
        assert_eq!(task.tier(), dfe_core::LeftoverTier::Possible);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
