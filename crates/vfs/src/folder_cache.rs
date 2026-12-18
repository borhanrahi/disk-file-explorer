//! Persistent, short-lived cache for ordinary folder scans.
//!
//! The Storage page and the analyzer both read whole folder trees. Keeping the
//! last tree on disk makes reopening a folder instant across restarts; the
//! cache is discarded whenever the folder watcher sees a change, and expires
//! after five minutes regardless.

use std::path::PathBuf;

use crate::scan::ScanResult;

const TTL_SECONDS: u64 = 300;

/// A cached tree for `path`, when it is recent and still about that folder.
pub fn load(path: &str) -> Option<ScanResult> {
    if crate::is_drive_root(path) {
        return None;
    }
    let file = cache_file(path)?;
    let age = std::fs::metadata(&file)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(u64::MAX);
    if age > TTL_SECONDS {
        return None;
    }
    let started = std::time::Instant::now();
    let cached = crate::cache::decode_public(&std::fs::read_to_string(&file).ok()?)?;
    let key = path.trim_end_matches(['\\', '/']);
    if !cached.root.path.eq_ignore_ascii_case(key) {
        return None;
    }
    let mut result = cached;
    result.elapsed = started.elapsed();
    result.index_age = Some(age);
    Some(result)
}

/// Keep `result` on disk for the next open of `path`.
pub fn store(path: &str, result: &ScanResult) {
    if crate::is_drive_root(path) || result.files > 1_500_000 {
        return;
    }
    let Some(file) = cache_file(path) else {
        return;
    };
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(file, crate::cache::encode_public(result));
}

/// Forget the cached tree for one folder; used by an explicit rescan.
pub fn discard(path: &str) {
    if let Some(file) = cache_file(path) {
        let _ = std::fs::remove_file(file);
    }
}

/// Forget every cached tree; called when the watcher reports a change.
pub fn discard_all() {
    let Some(dir) = cache_dir() else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let _ = std::fs::remove_file(entry.path());
    }
}

fn cache_dir() -> Option<PathBuf> {
    Some(
        dirs::data_local_dir()?
            .join("disk-file-explorer")
            .join("folder-cache"),
    )
}

fn cache_file(path: &str) -> Option<PathBuf> {
    let key = path.trim_end_matches(['\\', '/']).to_ascii_lowercase();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let mut name: String = key
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '_'
            }
        })
        .collect();
    name.truncate(48);
    Some(cache_dir()?.join(format!("{name}-{hash:016x}.scan")))
}
