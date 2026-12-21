//! Storage cleanup helpers: junk folder sizes, junk removal and duplicate files.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use dfe_core::Location;

use crate::scan::ScanNode;

const MAX_WALK_ENTRIES: usize = 200_000;
/// Files larger than this are not hashed; duplicates are only reported for
/// files that can be read end to end quickly.
const MAX_HASH_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct DuplicateGroup {
    pub size: u64,
    /// Every copy, first one included.
    pub paths: Vec<String>,
}

/// Recursive size of a directory, bounded and never following links.
pub fn dir_size(path: &Path) -> u64 {
    let mut budget = MAX_WALK_ENTRIES;
    dir_size_walk(path, &mut budget)
}

/// Create a Windows System Restore checkpoint. Needs administrator rights,
/// so the app runs this through its elevated `--restore-point` helper.
pub fn create_restore_point(description: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        let script = format!(
            "Checkpoint-Computer -Description '{}' -RestorePointType 'MODIFY_SETTINGS'",
            description.replace('\'', "''")
        );
        let output = crate::hidden_command("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .map_err(|error| error.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            let text = String::from_utf8_lossy(&output.stderr).trim().to_string();
            Err(if text.is_empty() {
                "The restore point could not be created".to_string()
            } else {
                text
            })
        }
    }
    #[cfg(not(windows))]
    {
        let _ = description;
        Err("System restore points are Windows-only".to_string())
    }
}

fn dir_size_walk(path: &Path, budget: &mut usize) -> u64 {
    let Ok(read_dir) = std::fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in read_dir.flatten() {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            total = total.saturating_add(dir_size_walk(&entry.path(), budget));
        } else if file_type.is_file() {
            if let Ok(metadata) = entry.metadata() {
                total = total.saturating_add(metadata.len());
            }
        }
    }
    total
}

/// Junk locations that exist and hold something: label, path, size.
pub fn junk_sizes(locations: &[Location]) -> Vec<(String, String, u64)> {
    locations
        .iter()
        .filter_map(|location| {
            let path = Path::new(&location.path);
            let size = if path.is_dir() {
                dir_size(path)
            } else if path.is_file() {
                std::fs::metadata(path)
                    .map(|metadata| metadata.len())
                    .unwrap_or(0)
            } else {
                return None;
            };
            (size > 0).then(|| (location.label.clone(), location.path.clone(), size))
        })
        .collect()
}

/// Total bytes in the current user's Recycle Bin, as Explorer reports it.
/// Walking `$Recycle.Bin` directly also counts other users' SID folders that
/// Explorer never shows, which made an empty bin read as gigabytes.
pub fn recycle_bin_size() -> u64 {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
        use windows::core::PCWSTR;

        let mut total = 0u64;
        for drive in crate::drives::list_drives() {
            if !matches!(
                drive.kind,
                dfe_core::DriveKind::Fixed | dfe_core::DriveKind::Removable
            ) {
                continue;
            }
            let root = format!("{}\\", drive.mount_point.trim_end_matches('\\'));
            let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
            let mut info = SHQUERYRBINFO {
                cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
                i64Size: 0,
                i64NumItems: 0,
            };
            let result = unsafe { SHQueryRecycleBinW(PCWSTR(wide.as_ptr()), &mut info) };
            if result.is_ok() {
                total = total.saturating_add(info.i64Size.max(0) as u64);
            }
        }
        total
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// Live counters for a cleanup, shared between the deleting task and the UI.
#[derive(Clone, Default)]
pub struct CleanProgress {
    pub total: Arc<AtomicU64>,
    pub freed: Arc<AtomicU64>,
    /// Bytes examined, deleted or skipped, so the bar advances through a cache
    /// full of locked or read-only files.
    pub processed: Arc<AtomicU64>,
    pub removed: Arc<AtomicU64>,
    pub failed: Arc<AtomicU64>,
    pub finished: Arc<AtomicBool>,
}

impl CleanProgress {
    pub fn ratio(&self) -> f32 {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 {
            return 0.;
        }
        let processed = self.processed.load(Ordering::Relaxed);
        let freed = self.freed.load(Ordering::Relaxed);
        (processed.max(freed) as f32 / total as f32).clamp(0., 1.)
    }
}

/// Folders nothing may be removed from, whatever a rule says. Lowercase
/// substrings of a forward-slashed path.
const PROTECTED: [&str; 8] = [
    "/system volume information/",
    "/$recycle.bin/",
    "/windows/system32/",
    "/windows/servicing/",
    "/windows/winsxs/",
    "/windows/security/",
    "/windows/installer/",
    "/config.msi/",
];

/// True when `path` sits inside a folder no cleaner may touch.
pub fn is_protected(path: &Path) -> bool {
    let normalized = format!(
        "/{}/",
        path.to_string_lossy().replace('\\', "/").to_lowercase()
    );
    PROTECTED.iter().any(|pattern| normalized.contains(pattern))
}

/// Delete the contents of the junk folders (the folders themselves stay) and
/// return the bytes actually freed. Locked files are skipped.
pub fn clean_junk(locations: &[Location]) -> u64 {
    clean_junk_with_progress(locations, &CleanProgress::default())
}

/// Same as [`clean_junk`], reporting live counts and tolerating locked or
/// read-only files instead of abandoning a whole folder.
pub fn clean_junk_with_progress(locations: &[Location], progress: &CleanProgress) -> u64 {
    let mut freed = 0u64;
    for location in locations {
        let path = Path::new(&location.path);
        if is_protected(path) {
            continue;
        }
        if path.is_file() {
            freed = freed.saturating_add(remove_old(path, progress));
            continue;
        }
        if !path.is_dir() {
            continue;
        }
        let Ok(read_dir) = std::fs::read_dir(path) else {
            progress.failed.fetch_add(1, Ordering::Relaxed);
            continue;
        };
        for entry in read_dir.flatten() {
            let entry_path = entry.path();
            if is_protected(&entry_path) {
                continue;
            }
            freed = freed.saturating_add(remove_old(&entry_path, progress));
        }
    }
    progress.finished.store(true, Ordering::Relaxed);
    freed
}

/// Remove `path` and everything under it. Returns the bytes really freed;
/// read-only files get their bit cleared and a retry.
fn remove_old(path: &Path, progress: &CleanProgress) -> u64 {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        progress.failed.fetch_add(1, Ordering::Relaxed);
        return 0;
    };
    if metadata.file_type().is_symlink() {
        let removed = std::fs::remove_file(path)
            .or_else(|_| std::fs::remove_dir(path))
            .is_ok();
        if removed {
            progress.removed.fetch_add(1, Ordering::Relaxed);
        } else {
            progress.failed.fetch_add(1, Ordering::Relaxed);
        }
        return 0;
    }
    if metadata.is_dir() {
        let mut freed = 0u64;
        if let Ok(read_dir) = std::fs::read_dir(path) {
            for entry in read_dir.flatten() {
                let child = entry.path();
                if is_protected(&child) {
                    continue;
                }
                freed = freed.saturating_add(remove_old(&child, progress));
            }
        }
        // Only succeeds once nothing locked is left inside.
        let _ = std::fs::remove_dir(path);
        return freed;
    }
    let size = metadata.len();
    // Count every file as examined, so the bar moves through caches whose
    // entries are locked or read-only.
    progress.processed.fetch_add(size, Ordering::Relaxed);
    if std::fs::remove_file(path).is_err() {
        let mut permissions = metadata.permissions();
        if permissions.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            let _ = std::fs::set_permissions(path, permissions);
        }
        if std::fs::remove_file(path).is_err() {
            progress.failed.fetch_add(1, Ordering::Relaxed);
            return 0;
        }
    }
    progress.freed.fetch_add(size, Ordering::Relaxed);
    progress.removed.fetch_add(1, Ordering::Relaxed);
    size
}

/// Empty the Windows Recycle Bin without a confirmation dialog.
pub fn empty_recycle_bin() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{
            SHEmptyRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND,
        };
        use windows::core::PCWSTR;

        unsafe {
            SHEmptyRecycleBinW(
                None,
                PCWSTR::null(),
                SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
            )
            .is_ok()
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Files with identical content under `node`, biggest waste first.
///
/// Three passes keep the IO small: group by size (files with a unique size
/// are never opened), hash the first 64 KB of each size group, and read the
/// whole file only when the first block also matches.
pub fn find_duplicates(node: &ScanNode) -> Vec<DuplicateGroup> {
    let mut files: Vec<(u64, &str)> = Vec::new();
    collect_files(node, &mut files);
    files.sort_by(|a, b| b.0.cmp(&a.0));

    let mut groups = Vec::new();
    let mut index = 0;
    while index < files.len() {
        let size = files[index].0;
        let mut end = index;
        while end < files.len() && files[end].0 == size {
            end += 1;
        }
        if size > 0 && end - index > 1 && size <= MAX_HASH_BYTES {
            let mut by_head: HashMap<u64, Vec<&str>> = HashMap::new();
            for (_, path) in &files[index..end] {
                if let Some(hash) = hash_head(Path::new(path), size) {
                    by_head.entry(hash).or_default().push(path);
                }
            }
            let mut by_full: HashMap<u64, Vec<String>> = HashMap::new();
            for (_, candidates) in by_head {
                if candidates.len() < 2 {
                    continue;
                }
                for path in candidates {
                    if let Some(hash) = hash_file(Path::new(path)) {
                        by_full.entry(hash).or_default().push(path.to_string());
                    }
                }
            }
            for (_, paths) in by_full {
                if paths.len() > 1 {
                    groups.push(DuplicateGroup { size, paths });
                }
            }
        }
        index = end;
    }
    groups.sort_by(|a, b| {
        b.size
            .saturating_mul(b.paths.len() as u64)
            .cmp(&a.size.saturating_mul(a.paths.len() as u64))
    });
    groups
}

/// Folders with no files anywhere beneath them, deepest first so they can be
/// removed in order.
pub fn find_empty_folders(node: &ScanNode) -> Vec<String> {
    let mut out = Vec::new();
    for child in &node.children {
        if child.is_dir {
            collect_empty(child, &mut out);
        }
    }
    out.sort_by(|a, b| b.len().cmp(&a.len()));
    out
}

/// True when the subtree holds no files at all.
fn collect_empty(node: &ScanNode, out: &mut Vec<String>) -> bool {
    let mut empty = true;
    for child in &node.children {
        if child.is_dir {
            let child_empty = collect_empty(child, out);
            empty &= child_empty;
        } else {
            empty = false;
        }
    }
    if empty {
        out.push(node.path.clone());
    }
    empty
}

/// Remove folders that hold nothing. Returns how many went away.
pub fn remove_empty_folders(folders: &[String]) -> usize {
    folders
        .iter()
        .filter(|path| std::fs::remove_dir(Path::new(path)).is_ok())
        .count()
}

fn collect_files<'a>(node: &'a ScanNode, out: &mut Vec<(u64, &'a str)>) {
    for child in &node.children {
        if child.is_dir {
            collect_files(child, out);
        } else {
            out.push((child.size, child.path.as_str()));
        }
    }
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn fnv_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// Hash of the first 64 KB, enough to drop almost every false pair without
/// reading the rest of the file.
fn hash_head(path: &Path, size: u64) -> Option<u64> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut buffer = [0u8; 64 * 1024];
    let want = usize::try_from(size.min(buffer.len() as u64)).ok()?;
    let mut filled = 0;
    while filled < want {
        let read = file.read(&mut buffer[filled..want]).ok()?;
        if read == 0 {
            break;
        }
        filled += read;
    }
    Some(fnv_update(FNV_OFFSET, &buffer[..filled]))
}

fn hash_file(path: &Path) -> Option<u64> {
    let metadata = std::fs::metadata(path).ok()?;
    if metadata.len() > MAX_HASH_BYTES {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let mut hash = FNV_OFFSET;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).ok()?;
        if read == 0 {
            break;
        }
        hash = fnv_update(hash, &buffer[..read]);
    }
    Some(hash)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("dfe-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn duplicate_files_are_grouped_and_unique_ones_ignored() {
        let root = scratch("dupes");
        std::fs::write(root.join("a.txt"), b"same content").unwrap();
        std::fs::write(root.join("b.txt"), b"same content").unwrap();
        std::fs::write(root.join("c.txt"), b"different").unwrap();
        std::fs::write(root.join("d.bin"), b"same content").unwrap();

        let scan = crate::scan(root.to_str().unwrap());
        let groups = find_duplicates(&scan.root);

        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].paths.len(), 3);
        assert_eq!(groups[0].size, 12);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn empty_folders_are_found_and_removed_deepest_first() {
        let root = scratch("empty");
        let empty_nested = root.join("empty").join("nested");
        std::fs::create_dir_all(&empty_nested).unwrap();
        let full = root.join("full");
        std::fs::create_dir_all(&full).unwrap();
        std::fs::write(full.join("a.txt"), b"data").unwrap();

        let scan = crate::scan(root.to_str().unwrap());
        let folders = find_empty_folders(&scan.root);

        assert_eq!(folders.len(), 2);
        assert!(folders[0].ends_with("nested"));
        let removed = remove_empty_folders(&folders);
        assert_eq!(removed, 2);
        assert!(!root.join("empty").exists());
        assert!(full.is_dir());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn recently_touched_junk_is_cleaned_too() {
        let root = scratch("fresh");
        let junk = root.join("junk");
        std::fs::create_dir_all(&junk).unwrap();
        std::fs::write(junk.join("fresh.bin"), vec![0u8; 10]).unwrap();
        let location = Location {
            id: "junk".to_string(),
            label: "Junk".to_string(),
            path: junk.to_string_lossy().to_string(),
            kind: "junk".to_string(),
        };

        let freed = clean_junk(std::slice::from_ref(&location));

        assert_eq!(freed, 10);
        assert!(!junk.join("fresh.bin").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn protected_folders_are_never_cleaned() {
        assert!(is_protected(Path::new(r"C:\Windows\WinSxS\tmp")));
        assert!(is_protected(Path::new(r"C:\$Recycle.Bin\S-1-5")));
        assert!(is_protected(Path::new(
            r"D:\System Volume Information\tracking.log"
        )));
        assert!(!is_protected(Path::new(
            r"C:\Users\me\AppData\Local\Temp"
        )));
    }

    #[test]
    fn junk_sizes_and_clean_respect_the_folder() {
        let root = scratch("junk");
        let junk = root.join("junk");
        std::fs::create_dir_all(junk.join("nested")).unwrap();
        std::fs::write(junk.join("nested").join("a.bin"), vec![0u8; 100]).unwrap();
        std::fs::write(junk.join("b.bin"), vec![0u8; 50]).unwrap();
        // Older than the age guard, or the cleaner would leave them alone.
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 86_400);
        for file in [junk.join("nested").join("a.bin"), junk.join("b.bin")] {
            let handle = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
            handle.set_modified(old).unwrap();
        }
        let location = Location {
            id: "junk".to_string(),
            label: "Junk".to_string(),
            path: junk.to_string_lossy().to_string(),
            kind: "junk".to_string(),
        };

        let sizes = junk_sizes(std::slice::from_ref(&location));
        assert_eq!(sizes.len(), 1);
        assert_eq!(sizes[0].2, 150);

        let freed = clean_junk(std::slice::from_ref(&location));
        assert_eq!(freed, 150);
        assert!(junk.is_dir());
        assert_eq!(dir_size(&junk), 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn a_clean_removes_read_only_files_and_reports_progress() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dfe-clean-{nanos}"));
        let cache = root.join("cache");
        std::fs::create_dir_all(cache.join("nested")).unwrap();
        std::fs::write(cache.join("a.bin"), b"12345").unwrap();
        std::fs::write(cache.join("nested").join("b.bin"), b"123").unwrap();
        // Older than the age guard, or the cleaner would leave them alone.
        let old = SystemTime::now() - std::time::Duration::from_secs(2 * 86_400);
        for file in [cache.join("a.bin"), cache.join("nested").join("b.bin")] {
            let handle = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
            handle.set_modified(old).unwrap();
        }
        let mut permissions = std::fs::metadata(cache.join("a.bin"))
            .unwrap()
            .permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(cache.join("a.bin"), permissions).unwrap();

        let location = Location {
            id: "test".into(),
            label: "Test".into(),
            path: cache.to_string_lossy().into(),
            kind: "app".into(),
        };
        let progress = CleanProgress::default();
        progress.total.store(8, Ordering::Relaxed);
        let freed = clean_junk_with_progress(&[location], &progress);

        assert_eq!(freed, 8);
        assert_eq!(progress.removed.load(Ordering::Relaxed), 2);
        assert_eq!(progress.failed.load(Ordering::Relaxed), 0);
        assert!(progress.finished.load(Ordering::Relaxed));
        assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
}