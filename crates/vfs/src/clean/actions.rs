//! What a Deep Clean rule can do. Every action has a scan half (measure only,
//! never touches anything) and an execute half.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use super::RuleScan;
use super::guards;
use super::sqlite::{self, Db};
use crate::cleanup::CleanProgress;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Action {
    /// Delete files and folders matching the glob patterns. A pattern ending
    /// in `\*` clears the contents and leaves the folder itself.
    #[serde(rename = "delete")]
    Delete { paths: Vec<String> },
    /// Run a command with no window. Frees no bytes; used for caches kept
    /// behind a program (flush DNS, rotate logs).
    #[serde(rename = "shell")]
    Shell { command: String },
    /// Run SQLite `VACUUM` on each matching database.
    #[serde(rename = "sqlite.vacuum")]
    SqliteVacuum { paths: Vec<String> },
    /// Delete registry keys (`HKCU\...`, `HKLM\...`).
    #[serde(rename = "winreg")]
    Winreg { keys: Vec<String> },
    /// Remove dot-separated keys from JSON files.
    #[serde(rename = "json")]
    Json {
        path: String,
        #[serde(default)]
        delete: Vec<String>,
    },
    /// Clear the cookie tables of browser cookie stores.
    #[serde(rename = "cookie")]
    Cookie { paths: Vec<String> },
    #[serde(rename = "chrome.autofill")]
    ChromeAutofill { paths: Vec<String> },
    #[serde(rename = "chrome.keywords")]
    ChromeKeywords { paths: Vec<String> },
    #[serde(rename = "chrome.history")]
    ChromeHistory { paths: Vec<String> },
    #[serde(rename = "mozilla.url.history")]
    MozillaUrlHistory { paths: Vec<String> },
    #[serde(rename = "mozilla.favicons")]
    MozillaFavicons { paths: Vec<String> },
    /// Walk `roots` for files whose name matches one of `names`.
    #[serde(rename = "deepscan")]
    DeepScan {
        roots: Vec<String>,
        names: Vec<String>,
    },
    /// Overwrite the free space of a volume with zeros. Not used by the
    /// shipped rules; the Junk Cleaner page offers it as its own action.
    #[serde(rename = "wipe.free_space")]
    WipeFreeSpace { drives: Vec<String> },
}

impl Action {
    /// Measure only. Never changes anything.
    pub fn scan(&self, exclusions: &[String]) -> RuleScan {
        match self {
            Action::Delete { paths } => scan_delete(paths, exclusions),
            Action::Shell { .. } => RuleScan {
                items: 1,
                applicable: true,
                ..RuleScan::default()
            },
            Action::SqliteVacuum { paths } => scan_vacuum(paths, exclusions),
            Action::Winreg { keys } => scan_winreg(keys),
            Action::Json { path, delete } => scan_json(path, delete),
            Action::Cookie { paths } => scan_sql(paths, COOKIES, exclusions),
            Action::ChromeAutofill { paths } => scan_sql(paths, AUTOFILL, exclusions),
            Action::ChromeKeywords { paths } => scan_sql(paths, KEYWORDS, exclusions),
            Action::ChromeHistory { paths } => scan_sql(paths, CHROME_HISTORY, exclusions),
            Action::MozillaUrlHistory { paths } => scan_sql(paths, MOZ_HISTORY, exclusions),
            Action::MozillaFavicons { paths } => scan_sql(paths, MOZ_FAVICONS, exclusions),
            Action::DeepScan { roots, names } => scan_deep(roots, names, exclusions),
            Action::WipeFreeSpace { .. } => RuleScan::default(),
        }
    }

    /// Do the work. Returns (bytes freed, items that failed).
    pub fn execute(
        &self,
        exclusions: &[String],
        progress: &CleanProgress,
        cancel: &AtomicBool,
    ) -> (u64, u64) {
        match self {
            Action::Delete { paths } => execute_delete(paths, exclusions, progress, cancel),
            Action::Shell { command } => {
                if run_shell(command) {
                    (0, 0)
                } else {
                    progress.failed.fetch_add(1, Ordering::Relaxed);
                    (0, 1)
                }
            }
            Action::SqliteVacuum { paths } => execute_vacuum(paths, exclusions, progress, cancel),
            Action::Winreg { keys } => execute_winreg(keys, progress),
            Action::Json { path, delete } => execute_json(path, delete, progress),
            Action::Cookie { paths } => execute_sql(paths, COOKIES, exclusions, progress, cancel),
            Action::ChromeAutofill { paths } => {
                execute_sql(paths, AUTOFILL, exclusions, progress, cancel)
            }
            Action::ChromeKeywords { paths } => {
                execute_sql(paths, KEYWORDS, exclusions, progress, cancel)
            }
            Action::ChromeHistory { paths } => {
                execute_sql(paths, CHROME_HISTORY, exclusions, progress, cancel)
            }
            Action::MozillaUrlHistory { paths } => {
                execute_sql(paths, MOZ_HISTORY, exclusions, progress, cancel)
            }
            Action::MozillaFavicons { paths } => {
                execute_sql(paths, MOZ_FAVICONS, exclusions, progress, cancel)
            }
            Action::DeepScan { roots, names } => {
                execute_deep(roots, names, exclusions, progress, cancel)
            }
            Action::WipeFreeSpace { drives } => {
                let mut written = 0u64;
                for drive in drives {
                    for path in expand_glob(drive) {
                        if let Ok(bytes) = wipe_free_space(&path, progress, cancel) {
                            written += bytes;
                        }
                    }
                }
                (0, written)
            }
        }
    }
}

// ---------------------------------------------------------------- paths

/// Expand `%VAR%` references. Unknown variables stay as written.
pub(crate) fn expand_variables(value: &str) -> String {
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

/// Expand a pattern with `*` and `?` in any segment and keep what exists.
pub(crate) fn expand_glob(pattern: &str) -> Vec<PathBuf> {
    let text = expand_variables(pattern).replace('/', std::path::MAIN_SEPARATOR_STR);
    let mut prefix = String::new();
    let mut segments: Vec<String> = Vec::new();
    for component in Path::new(&text).components() {
        use std::path::Component;
        match component {
            Component::Prefix(value) => {
                prefix.push_str(&value.as_os_str().to_string_lossy());
            }
            Component::RootDir => prefix.push(std::path::MAIN_SEPARATOR),
            Component::Normal(segment) => segments.push(segment.to_string_lossy().to_string()),
            Component::CurDir => {}
            Component::ParentDir => segments.push("..".to_string()),
        }
    }
    if prefix.is_empty() {
        prefix.push('.');
    }
    let mut current = vec![PathBuf::from(prefix)];
    for segment in segments {
        if segment.contains('*') || segment.contains('?') {
            let needle = segment.to_lowercase();
            let mut next = Vec::new();
            for base in &current {
                let Ok(entries) = std::fs::read_dir(base) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_lowercase();
                    if guards::wildcard_match(&needle, &name) {
                        next.push(entry.path());
                    }
                }
            }
            current = next;
        } else {
            for base in current.iter_mut() {
                base.push(&segment);
            }
        }
        if current.is_empty() || current.len() > 4000 {
            break;
        }
    }
    current.retain(|path| path.exists());
    current
}

fn expand_patterns(patterns: &[String]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for pattern in patterns {
        for path in expand_glob(pattern) {
            if !out.contains(&path) {
                out.push(path);
            }
        }
    }
    out
}

// ---------------------------------------------------------------- delete

enum Probe {
    Free,
    Locked,
    Denied,
}

/// Can this file be written without trouble? A sharing violation means another
/// process holds it; access denied means it belongs to someone with more rights.
fn probe(path: &Path, metadata: &std::fs::Metadata) -> Probe {
    if metadata.permissions().readonly() {
        return Probe::Free;
    }
    match std::fs::OpenOptions::new().write(true).open(path) {
        Ok(_) => Probe::Free,
        Err(error) if error.raw_os_error() == Some(32) => Probe::Locked,
        Err(error)
            if error.kind() == std::io::ErrorKind::PermissionDenied
                || error.raw_os_error() == Some(5) =>
        {
            Probe::Denied
        }
        Err(_) => Probe::Free,
    }
}

fn scan_entry(path: &Path, scan: &mut RuleScan, exclusions: &[String], depth: usize) {
    if depth > 32 || guards::is_protected(path, exclusions) {
        return;
    }
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return;
    };
    if metadata.file_type().is_symlink() {
        scan.items += 1;
        return;
    }
    if metadata.is_dir() {
        match std::fs::read_dir(path) {
            Ok(entries) => {
                for entry in entries.flatten() {
                    scan_entry(&entry.path(), scan, exclusions, depth + 1);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                scan.denied += 1;
                scan.needs_admin = true;
            }
            Err(_) => {}
        }
        return;
    }
    scan.items += 1;
    scan.size += metadata.len();
    match probe(path, &metadata) {
        Probe::Free => {}
        Probe::Locked => scan.locked += 1,
        Probe::Denied => {
            scan.denied += 1;
            scan.needs_admin = true;
        }
    }
}

fn scan_delete(patterns: &[String], exclusions: &[String]) -> RuleScan {
    let mut scan = RuleScan::default();
    for path in expand_patterns(patterns) {
        scan_entry(&path, &mut scan, exclusions, 0);
    }
    scan.applicable = scan.items > 0;
    scan
}

fn execute_delete(
    patterns: &[String],
    exclusions: &[String],
    progress: &CleanProgress,
    cancel: &AtomicBool,
) -> (u64, u64) {
    let mut freed = 0u64;
    let mut failed = 0u64;
    for path in expand_patterns(patterns) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if guards::is_protected(&path, exclusions) {
            continue;
        }
        freed += remove_entry(&path, exclusions, progress, cancel, &mut failed, 0);
    }
    (freed, failed)
}

fn remove_entry(
    path: &Path,
    exclusions: &[String],
    progress: &CleanProgress,
    cancel: &AtomicBool,
    failed: &mut u64,
    depth: usize,
) -> u64 {
    if depth > 32 || cancel.load(Ordering::Relaxed) || guards::is_protected(path, exclusions) {
        return 0;
    }
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if metadata.file_type().is_symlink() {
        if std::fs::remove_file(path)
            .or_else(|_| std::fs::remove_dir(path))
            .is_ok()
        {
            progress.removed.fetch_add(1, Ordering::Relaxed);
        } else {
            *failed += 1;
            progress.failed.fetch_add(1, Ordering::Relaxed);
        }
        return 0;
    }
    if metadata.is_dir() {
        let mut freed = 0;
        if let Ok(entries) = std::fs::read_dir(path) {
            for entry in entries.flatten() {
                freed += remove_entry(
                    &entry.path(),
                    exclusions,
                    progress,
                    cancel,
                    failed,
                    depth + 1,
                );
            }
        }
        let _ = std::fs::remove_dir(path);
        return freed;
    }
    let size = metadata.len();
    progress.processed.fetch_add(size, Ordering::Relaxed);
    if std::fs::remove_file(path).is_err() {
        let mut permissions = metadata.permissions();
        if permissions.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            let _ = std::fs::set_permissions(path, permissions);
        }
        if std::fs::remove_file(path).is_err() {
            *failed += 1;
            progress.failed.fetch_add(1, Ordering::Relaxed);
            return 0;
        }
    }
    progress.freed.fetch_add(size, Ordering::Relaxed);
    progress.removed.fetch_add(1, Ordering::Relaxed);
    size
}

// ---------------------------------------------------------------- deep scan

fn walk_deep(
    dir: &Path,
    names: &[String],
    exclusions: &[String],
    budget: &mut usize,
    depth: usize,
    out: &mut Vec<PathBuf>,
) {
    if depth > 16 || *budget == 0 || guards::is_protected(dir, exclusions) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            walk_deep(&path, names, exclusions, budget, depth + 1, out);
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if names
            .iter()
            .any(|pattern| guards::wildcard_match(&pattern.to_lowercase(), &name))
            && !guards::is_protected(&path, exclusions)
        {
            out.push(path);
        }
    }
}

fn deep_matches(roots: &[String], names: &[String], exclusions: &[String]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut budget = 150_000usize;
    for root in roots {
        for path in expand_patterns(std::slice::from_ref(root)) {
            walk_deep(&path, names, exclusions, &mut budget, 0, &mut out);
        }
    }
    out
}

fn scan_deep(roots: &[String], names: &[String], exclusions: &[String]) -> RuleScan {
    let mut scan = RuleScan::default();
    for path in deep_matches(roots, names, exclusions) {
        let Ok(metadata) = std::fs::metadata(&path) else {
            continue;
        };
        scan.items += 1;
        scan.size += metadata.len();
        match probe(&path, &metadata) {
            Probe::Free => {}
            Probe::Locked => scan.locked += 1,
            Probe::Denied => {
                scan.denied += 1;
                scan.needs_admin = true;
            }
        }
    }
    scan.applicable = scan.items > 0;
    scan
}

fn execute_deep(
    roots: &[String],
    names: &[String],
    exclusions: &[String],
    progress: &CleanProgress,
    cancel: &AtomicBool,
) -> (u64, u64) {
    let mut freed = 0u64;
    let mut failed = 0u64;
    for path in deep_matches(roots, names, exclusions) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        freed += remove_entry(&path, exclusions, progress, cancel, &mut failed, 0);
    }
    (freed, failed)
}

// ---------------------------------------------------------------- sqlite

struct SqlTarget {
    table: &'static str,
    count_sql: &'static str,
    size_sql: &'static str,
    delete_sql: &'static [&'static str],
}

const COOKIES: &[SqlTarget] = &[
    SqlTarget {
        table: "cookies",
        count_sql: "SELECT COUNT(*) FROM cookies",
        size_sql: "SELECT COALESCE(SUM(LENGTH(host_key)+LENGTH(name)+COALESCE(LENGTH(encrypted_value),0)+COALESCE(LENGTH(value),0)),0) FROM cookies",
        delete_sql: &["DELETE FROM cookies"],
    },
    SqlTarget {
        table: "moz_cookies",
        count_sql: "SELECT COUNT(*) FROM moz_cookies",
        size_sql: "SELECT COALESCE(SUM(LENGTH(host)+LENGTH(name)+COALESCE(LENGTH(value),0)),0) FROM moz_cookies",
        delete_sql: &["DELETE FROM moz_cookies"],
    },
];

const AUTOFILL: &[SqlTarget] = &[SqlTarget {
    table: "autofill",
    count_sql: "SELECT COUNT(*) FROM autofill",
    size_sql: "SELECT COALESCE(SUM(LENGTH(name)+COALESCE(LENGTH(value),0)),0) FROM autofill",
    delete_sql: &["DELETE FROM autofill"],
}];

const KEYWORDS: &[SqlTarget] = &[SqlTarget {
    table: "keywords",
    count_sql: "SELECT COUNT(*) FROM keywords",
    size_sql: "SELECT COALESCE(SUM(LENGTH(short_name)+LENGTH(keyword)+LENGTH(url)),0) FROM keywords",
    delete_sql: &["DELETE FROM keywords"],
}];

const CHROME_HISTORY: &[SqlTarget] = &[SqlTarget {
    table: "urls",
    count_sql: "SELECT COUNT(*) FROM urls",
    size_sql: "SELECT COALESCE(SUM(LENGTH(url)+COALESCE(LENGTH(title),0)),0) FROM urls",
    delete_sql: &["DELETE FROM visits", "DELETE FROM urls"],
}];

const MOZ_HISTORY: &[SqlTarget] = &[SqlTarget {
    table: "moz_places",
    count_sql: "SELECT COUNT(*) FROM moz_places",
    size_sql: "SELECT COALESCE(SUM(LENGTH(url)+COALESCE(LENGTH(title),0)),0) FROM moz_places",
    delete_sql: &["DELETE FROM moz_places"],
}];

const MOZ_FAVICONS: &[SqlTarget] = &[SqlTarget {
    table: "moz_icons",
    count_sql: "SELECT COUNT(*) FROM moz_icons",
    size_sql: "SELECT COALESCE(SUM(LENGTH(icon_url)+COALESCE(LENGTH(data),0)),0) FROM moz_icons",
    delete_sql: &[
        "DELETE FROM moz_icons_to_pages",
        "DELETE FROM moz_pages_w_icons",
        "DELETE FROM moz_icons",
    ],
}];

fn scan_sql(patterns: &[String], targets: &'static [SqlTarget], exclusions: &[String]) -> RuleScan {
    let mut scan = RuleScan::default();
    for path in expand_patterns(patterns) {
        if guards::is_protected(&path, exclusions) || !path.is_file() {
            continue;
        }
        let Ok(db) = Db::open(&path) else {
            scan.notes
                .push(format!("{}: could not open", path.display()));
            continue;
        };
        for target in targets {
            if !db.has_table(target.table) {
                continue;
            }
            let items = db.query_i64(target.count_sql).unwrap_or(0).max(0) as u64;
            let size = db.query_i64(target.size_sql).unwrap_or(0).max(0) as u64;
            scan.items += items;
            scan.size += size;
            break;
        }
    }
    scan.applicable = scan.items > 0;
    scan
}

fn execute_sql(
    patterns: &[String],
    targets: &'static [SqlTarget],
    exclusions: &[String],
    progress: &CleanProgress,
    cancel: &AtomicBool,
) -> (u64, u64) {
    let mut freed = 0u64;
    let mut failed = 0u64;
    for path in expand_patterns(patterns) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if guards::is_protected(&path, exclusions) || !path.is_file() {
            continue;
        }
        let before = sqlite::file_len(&path);
        let Ok(db) = Db::open(&path) else {
            failed += 1;
            progress.failed.fetch_add(1, Ordering::Relaxed);
            continue;
        };
        let mut matched = false;
        let mut deleted = 0u64;
        for target in targets {
            if !db.has_table(target.table) {
                continue;
            }
            matched = true;
            let rows = db.query_i64(target.count_sql).unwrap_or(0).max(0) as u64;
            let mut ok = true;
            for sql in target.delete_sql {
                if let Err(error) = db.exec(sql) {
                    if !error.to_lowercase().contains("no such table") {
                        ok = false;
                    }
                }
            }
            if ok {
                deleted += rows;
            } else {
                failed += 1;
                progress.failed.fetch_add(1, Ordering::Relaxed);
            }
            break;
        }
        if !matched {
            continue;
        }
        let _ = db.exec("VACUUM");
        drop(db);
        let after = sqlite::file_len(&path);
        let delta = before.saturating_sub(after);
        freed += delta;
        progress.freed.fetch_add(delta, Ordering::Relaxed);
        progress
            .processed
            .fetch_add(delta.max(1), Ordering::Relaxed);
        progress.removed.fetch_add(deleted, Ordering::Relaxed);
    }
    (freed, failed)
}

fn scan_vacuum(patterns: &[String], exclusions: &[String]) -> RuleScan {
    let mut scan = RuleScan::default();
    for path in expand_patterns(patterns) {
        if guards::is_protected(&path, exclusions) || !path.is_file() {
            continue;
        }
        if let Some(bytes) = sqlite::reclaimable(&path) {
            if bytes > 0 {
                scan.items += 1;
                scan.size += bytes;
            }
        }
    }
    scan.applicable = scan.items > 0;
    scan
}

fn execute_vacuum(
    patterns: &[String],
    exclusions: &[String],
    progress: &CleanProgress,
    cancel: &AtomicBool,
) -> (u64, u64) {
    let mut freed = 0u64;
    let mut failed = 0u64;
    for path in expand_patterns(patterns) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if guards::is_protected(&path, exclusions) || !path.is_file() {
            continue;
        }
        let before = sqlite::file_len(&path);
        let Ok(db) = Db::open(&path) else {
            failed += 1;
            progress.failed.fetch_add(1, Ordering::Relaxed);
            continue;
        };
        if db.exec("VACUUM").is_err() {
            failed += 1;
            progress.failed.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        drop(db);
        let after = sqlite::file_len(&path);
        let delta = before.saturating_sub(after);
        freed += delta;
        progress.freed.fetch_add(delta, Ordering::Relaxed);
        progress
            .processed
            .fetch_add(delta.max(1), Ordering::Relaxed);
        progress.removed.fetch_add(1, Ordering::Relaxed);
    }
    (freed, failed)
}

// ---------------------------------------------------------------- registry

#[cfg(windows)]
fn split_hive(key: &str) -> Option<(winreg::RegKey, String)> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, HKEY_USERS};

    let (hive, rest) = key.split_once('\\')?;
    let root = match hive.to_ascii_uppercase().as_str() {
        "HKCU" | "HKEY_CURRENT_USER" => RegKey::predef(HKEY_CURRENT_USER),
        "HKLM" | "HKEY_LOCAL_MACHINE" => RegKey::predef(HKEY_LOCAL_MACHINE),
        "HKCR" | "HKEY_CLASSES_ROOT" => RegKey::predef(HKEY_CLASSES_ROOT),
        "HKU" | "HKEY_USERS" => RegKey::predef(HKEY_USERS),
        _ => return None,
    };
    let rest = rest.trim_end_matches('\\');
    if rest.is_empty() {
        return None;
    }
    Some((root, rest.to_string()))
}

fn scan_winreg(keys: &[String]) -> RuleScan {
    let mut scan = RuleScan::default();
    #[cfg(windows)]
    for key in keys {
        use winreg::enums::KEY_READ;
        let Some((root, rest)) = split_hive(key) else {
            continue;
        };
        if root.open_subkey_with_flags(&rest, KEY_READ).is_ok() {
            scan.items += 1;
        }
    }
    #[cfg(not(windows))]
    let _ = keys;
    scan.applicable = scan.items > 0;
    scan
}

fn execute_winreg(keys: &[String], progress: &CleanProgress) -> (u64, u64) {
    #[cfg(windows)]
    {
        let mut failed = 0u64;
        for key in keys {
            use winreg::enums::{KEY_READ, KEY_WRITE};
            let Some((root, rest)) = split_hive(key) else {
                failed += 1;
                continue;
            };
            let Some((parent, leaf)) = rest.rsplit_once('\\') else {
                failed += 1;
                continue;
            };
            let removed = root
                .open_subkey_with_flags(parent, KEY_READ | KEY_WRITE)
                .and_then(|key| key.delete_subkey_all(leaf))
                .is_ok();
            if removed {
                progress.removed.fetch_add(1, Ordering::Relaxed);
            } else {
                failed += 1;
                progress.failed.fetch_add(1, Ordering::Relaxed);
            }
        }
        (0, failed)
    }
    #[cfg(not(windows))]
    {
        let _ = (keys, progress);
        (0, 0)
    }
}

// ---------------------------------------------------------------- json

fn json_remove(root: &mut serde_json::Value, dotted: &str) -> bool {
    let parts: Vec<&str> = dotted.split('.').filter(|part| !part.is_empty()).collect();
    let Some((last, parents)) = parts.split_last() else {
        return false;
    };
    let mut node = root;
    for part in parents {
        node = match node {
            serde_json::Value::Object(map) => match map.get_mut(*part) {
                Some(child) => child,
                None => return false,
            },
            serde_json::Value::Array(items) => match part
                .parse::<usize>()
                .ok()
                .and_then(|index| items.get_mut(index))
            {
                Some(child) => child,
                None => return false,
            },
            _ => return false,
        };
    }
    match node {
        serde_json::Value::Object(map) => map.remove(*last).is_some(),
        serde_json::Value::Array(items) => match last.parse::<usize>() {
            Ok(index) if index < items.len() => {
                items.remove(index);
                true
            }
            _ => false,
        },
        _ => false,
    }
}

fn json_delta(path: &Path, delete: &[String]) -> Option<(u64, u64)> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let mut removed = 0u64;
    for key in delete {
        if json_remove(&mut value, key) {
            removed += 1;
        }
    }
    if removed == 0 {
        return Some((0, 0));
    }
    let after = serde_json::to_string(&value).ok()?;
    let delta = text.len().saturating_sub(after.len()) as u64;
    Some((delta, removed))
}

fn scan_json(pattern: &str, delete: &[String]) -> RuleScan {
    let mut scan = RuleScan::default();
    for path in expand_glob(pattern) {
        if let Some((delta, removed)) = json_delta(&path, delete) {
            if removed > 0 {
                scan.items += removed;
                scan.size += delta;
            }
        }
    }
    scan.applicable = scan.items > 0;
    scan
}

fn execute_json(pattern: &str, delete: &[String], progress: &CleanProgress) -> (u64, u64) {
    let mut freed = 0u64;
    let mut failed = 0u64;
    for path in expand_glob(pattern) {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let mut removed = 0u64;
        for key in delete {
            if json_remove(&mut value, key) {
                removed += 1;
            }
        }
        if removed == 0 {
            continue;
        }
        let Ok(after) = serde_json::to_string(&value) else {
            continue;
        };
        if std::fs::write(&path, &after).is_err() {
            failed += 1;
            progress.failed.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        let delta = text.len().saturating_sub(after.len()) as u64;
        freed += delta;
        progress.freed.fetch_add(delta, Ordering::Relaxed);
        progress.removed.fetch_add(removed, Ordering::Relaxed);
        progress
            .processed
            .fetch_add(delta.max(1), Ordering::Relaxed);
    }
    (freed, failed)
}

// ---------------------------------------------------------------- shell

fn run_shell(command: &str) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("cmd")
            .args(["/C", command])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("sh")
            .args(["-c", command])
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
}

// ---------------------------------------------------------------- free space

/// Free bytes on the volume holding `root`.
#[cfg(windows)]
pub fn free_bytes(root: &Path) -> u64 {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows::core::PCWSTR;

    let wide: Vec<u16> = root
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut free = 0u64;
    let ok = unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free), None, None) };
    if ok.is_ok() { free } else { 0 }
}

#[cfg(not(windows))]
pub fn free_bytes(_root: &Path) -> u64 {
    0
}

/// Overwrite the free space of the volume holding `root` with zeros and return
/// how many bytes were written. Stops early when the disk fills or the user
/// cancels; the filler file is removed again either way.
pub fn wipe_free_space(
    root: &Path,
    progress: &CleanProgress,
    cancel: &AtomicBool,
) -> Result<u64, String> {
    use std::io::Write;

    let free = free_bytes(root);
    if free < 8 * 1024 * 1024 {
        return Err("Not enough free space to wipe".to_string());
    }
    let target = root.join(".dfe-wipe.tmp");
    let mut file = std::fs::File::create(&target).map_err(|error| error.to_string())?;
    // Keep a small reserve so the volume never fills to the last byte.
    let budget = free.saturating_sub(4 * 1024 * 1024);
    progress.total.store(budget, Ordering::Relaxed);
    progress.processed.store(0, Ordering::Relaxed);
    let chunk = vec![0u8; 1024 * 1024];
    let mut written = 0u64;
    while written < budget && !cancel.load(Ordering::Relaxed) {
        let size = chunk.len().min((budget - written) as usize);
        if file.write_all(&chunk[..size]).is_err() {
            break;
        }
        written += size as u64;
        progress.processed.store(written, Ordering::Relaxed);
    }
    let _ = file.sync_all();
    drop(file);
    let _ = std::fs::remove_file(&target);
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("dfe-actions-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn globs_walk_wildcards_in_any_segment() {
        let root = scratch("glob");
        let profile = root.join("Profile 1").join("Cache");
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::write(profile.join("data_0"), b"12345").unwrap();
        std::fs::write(root.join("Profile 1").join("other.txt"), b"x").unwrap();
        let pattern = format!("{}\\*\\Cache\\*", root.display());
        let found = expand_glob(&pattern);
        assert_eq!(found.len(), 1);
        assert!(found[0].ends_with("data_0"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_delete_rule_measures_then_frees() {
        let root = scratch("delete");
        let folder = root.join("cache");
        std::fs::create_dir_all(folder.join("nested")).unwrap();
        std::fs::write(folder.join("a.bin"), vec![0u8; 100]).unwrap();
        std::fs::write(folder.join("nested").join("b.bin"), vec![0u8; 50]).unwrap();
        let pattern = format!("{}\\*", folder.display());
        let action = Action::Delete {
            paths: vec![pattern.clone()],
        };
        let scan = action.scan(&[]);
        assert_eq!(scan.items, 2);
        assert_eq!(scan.size, 150);
        assert!(scan.applicable);
        // The folder itself stays; its contents go.
        let progress = CleanProgress::default();
        let cancel = AtomicBool::new(false);
        let (freed, failed) = action.execute(&[], &progress, &cancel);
        assert_eq!(freed, 150);
        assert_eq!(failed, 0);
        assert!(folder.is_dir());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn user_exclusions_are_respected() {
        let root = scratch("excl");
        let file = root.join("keep.txt");
        std::fs::write(&file, b"hello").unwrap();
        let pattern = format!("{}\\*", root.display());
        let exclusions = vec![file.to_string_lossy().to_string()];
        let action = Action::Delete {
            paths: vec![pattern],
        };
        let scan = action.scan(&exclusions);
        assert_eq!(scan.items, 0);
        let progress = CleanProgress::default();
        let cancel = AtomicBool::new(false);
        action.execute(&exclusions, &progress, &cancel);
        assert!(file.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn json_keys_are_removed_and_measured() {
        let root = scratch("json");
        let path = root.join("settings.json");
        std::fs::write(
            &path,
            r#"{"a":1,"b":{"c":"long value to remove","d":2},"e":3}"#,
        )
        .unwrap();
        let action = Action::Json {
            path: path.to_string_lossy().to_string(),
            delete: vec!["b.c".to_string(), "missing".to_string()],
        };
        let scan = action.scan(&[]);
        assert_eq!(scan.items, 1);
        assert!(scan.size > 0);
        let progress = CleanProgress::default();
        let cancel = AtomicBool::new(false);
        let (freed, failed) = action.execute(&[], &progress, &cancel);
        assert_eq!(failed, 0);
        assert_eq!(freed, scan.size);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("long value"));
        assert!(text.contains("\"e\":3"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn sql_actions_scan_and_delete_rows() {
        let root = scratch("sql");
        let path = root.join("Cookies");
        {
            // Build a database with a chrome-style cookies table.
            let db = create_db(&path);
            db.exec(
                "CREATE TABLE cookies (host_key TEXT, name TEXT, encrypted_value BLOB, value TEXT)",
            )
            .unwrap();
            for index in 0..200 {
                db.exec(&format!(
                    "INSERT INTO cookies VALUES ('.example.com', 'session{index}', zeroblob(400), '')"
                ))
                .unwrap();
            }
        }
        let action = Action::Cookie {
            paths: vec![path.to_string_lossy().to_string()],
        };
        let scan = action.scan(&[]);
        assert_eq!(scan.items, 200);
        assert!(scan.size > 0);
        let progress = CleanProgress::default();
        let cancel = AtomicBool::new(false);
        let (freed, failed) = action.execute(&[], &progress, &cancel);
        assert_eq!(failed, 0);
        assert!(freed > 0);
        let db = Db::open(&path).unwrap();
        assert_eq!(db.query_i64("SELECT COUNT(*) FROM cookies"), Some(0));
        drop(db);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn vacuum_measures_free_pages() {
        let root = scratch("vacuum");
        let path = root.join("places.sqlite");
        {
            let db = create_db(&path);
            db.exec("CREATE TABLE moz_places (url TEXT, title TEXT)")
                .unwrap();
            for index in 0..100 {
                db.exec(&format!(
                    "INSERT INTO moz_places VALUES ('https://example.com/{index}', 'A long enough page title {index}')"
                ))
                .unwrap();
            }
            db.exec("DELETE FROM moz_places").unwrap();
        }
        let action = Action::SqliteVacuum {
            paths: vec![path.to_string_lossy().to_string()],
        };
        let scan = action.scan(&[]);
        assert!(scan.size > 0);
        let progress = CleanProgress::default();
        let cancel = AtomicBool::new(false);
        let (freed, failed) = action.execute(&[], &progress, &cancel);
        assert_eq!(failed, 0);
        assert!(freed > 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn every_action_type_parses_from_rule_data() {
        let cases = [
            r#"{"type":"delete","paths":["x"]}"#,
            r#"{"type":"shell","command":"echo hi"}"#,
            r#"{"type":"sqlite.vacuum","paths":["x"]}"#,
            r#"{"type":"winreg","keys":["HKCU\\X"]}"#,
            r#"{"type":"json","path":"x.json","delete":["a"]}"#,
            r#"{"type":"cookie","paths":["x"]}"#,
            r#"{"type":"chrome.autofill","paths":["x"]}"#,
            r#"{"type":"chrome.keywords","paths":["x"]}"#,
            r#"{"type":"chrome.history","paths":["x"]}"#,
            r#"{"type":"mozilla.url.history","paths":["x"]}"#,
            r#"{"type":"mozilla.favicons","paths":["x"]}"#,
            r#"{"type":"deepscan","roots":["x"],"names":["*.tmp"]}"#,
            r#"{"type":"wipe.free_space","drives":["C:\\"]}"#,
        ];
        for case in cases {
            let parsed: Action =
                serde_json::from_str(case).unwrap_or_else(|e| panic!("{case}: {e}"));
            let _ = parsed.scan(&[]);
        }
    }

    /// Create an empty SQLite database at `path`.
    fn create_db(path: &Path) -> Db {
        use std::ffi::CString;
        let text = CString::new(path.to_string_lossy().as_bytes()).unwrap();
        let mut handle: *mut libsqlite3_sys::sqlite3 = std::ptr::null_mut();
        let flags = libsqlite3_sys::SQLITE_OPEN_READWRITE | libsqlite3_sys::SQLITE_OPEN_CREATE;
        let code = unsafe {
            libsqlite3_sys::sqlite3_open_v2(text.as_ptr(), &mut handle, flags, std::ptr::null())
        };
        assert_eq!(code, libsqlite3_sys::SQLITE_OK);
        let _ = unsafe { libsqlite3_sys::sqlite3_close(handle) };
        Db::open(path).unwrap()
    }
}
