//! Recursive folder scan used by the disk usage and disk analyzer views.
//!
//! The walk is deliberately conservative: it never follows symlinks or Windows
//! reparse points (so junctions cannot loop), keeps a global entry budget, and
//! only retains the largest children of each folder. Totals stay correct even
//! when a folder's child list is trimmed. Alongside the tree it aggregates
//! sizes per extension and keeps the largest files seen anywhere in the walk.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rayon::prelude::*;
use serde::Serialize;

/// What a running scan has seen so far. Shared with the UI, which polls it.
#[derive(Debug, Default)]
pub struct ScanProgress {
    files: AtomicU64,
    dirs: AtomicU64,
    bytes: AtomicU64,
}

impl ScanProgress {
    pub fn files(&self) -> u64 {
        self.files.load(Ordering::Relaxed)
    }

    pub fn dirs(&self) -> u64 {
        self.dirs.load(Ordering::Relaxed)
    }

    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }

    pub(crate) fn add_bytes(&self, bytes: u64) {
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanNode {
    pub name: String,
    pub path: String,
    pub size: u64,
    /// Bytes really occupied on disk when the source measured it, else 0.
    pub allocated: u64,
    /// Files under this node (1 for a file leaf).
    pub files: u64,
    /// Folders under this node (not counting this folder itself).
    pub dirs: u64,
    /// Unix seconds of the last modification; 0 when unknown.
    pub modified: u64,
    pub is_dir: bool,
    pub children: Vec<ScanNode>,
    /// Children dropped from `children` because the folder was huge.
    pub omitted: usize,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionStat {
    /// Lowercase extension without the dot, `(none)` for extensionless files.
    pub extension: String,
    pub size: u64,
    pub files: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileStat {
    pub name: String,
    pub path: String,
    pub size: u64,
    /// Unix seconds of the last modification, 0 when unknown.
    pub modified: u64,
}

/// Where the NTFS change journal stood when a scan was taken. If the journal
/// still reports the same values, nothing on the volume changed since.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalMark {
    pub id: u64,
    pub next_usn: i64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanResult {
    pub root: ScanNode,
    pub files: u64,
    pub dirs: u64,
    pub total: u64,
    /// Sum of allocated bytes when the source measured them, else 0.
    pub allocated: u64,
    /// The volume's own used-space figure from `$Bitmap`, when read.
    pub volume_used: Option<u64>,
    pub errors: u64,
    pub truncated: bool,
    /// Folders the process was not allowed to read, e.g. system-protected ones.
    pub skipped: Vec<String>,
    /// Set when the tree came from the NTFS `$MFT` instead of a directory walk.
    pub source_mft: bool,
    /// How long it took to produce this tree: a scan, or the cache read.
    #[serde(serialize_with = "seconds")]
    pub elapsed: Duration,
    /// Seconds since the stored index was written, when it came from one.
    pub index_age: Option<u64>,
    /// Per-extension totals, largest first.
    pub extensions: Vec<ExtensionStat>,
    /// Largest files in the tree, largest first.
    pub largest_files: Vec<FileStat>,
    /// Oldest files in the tree, oldest first.
    pub oldest_files: Vec<FileStat>,
    /// NTFS change journal position at scan time, when known.
    pub journal: Option<JournalMark>,
    /// Files marked sparse or compressed, and extra named streams, when the
    /// source measured them (the `$MFT` read does, a plain walk does not).
    pub sparse: u64,
    pub compressed: u64,
    pub streams: u64,
    /// True when this result came from the stored index instead of a fresh scan.
    pub cached: bool,
}

impl ScanResult {
    /// The whole result as JSON, for reports and other tools.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_string())
    }
}

/// Serialize a duration as fractional seconds.
fn seconds<S>(value: &Duration, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.serialize_f64(value.as_secs_f64())
}

const MAX_CHILDREN: usize = 128;
const MAX_LARGEST_FILES: usize = 64;

pub fn scan(path: &str) -> ScanResult {
    scan_with_progress(path, None)
}

/// Scan and report what has been seen so far through `progress`. A stored
/// index is served immediately when one exists; use [`scan_fresh`] to force a
/// real read.
pub fn scan_with_progress(path: &str, progress: Option<Arc<ScanProgress>>) -> ScanResult {
    #[cfg(windows)]
    {
        // Instant open: the last index for the drive is shown as-is.
        if let Some(cached) = crate::cache::load_any(path) {
            return cached;
        }
        // A folder is just a subtree of the drive index, when one exists.
        if let Some(result) = crate::cache::scan_from_drive_index(path) {
            return result;
        }
    }
    scan_fresh(path, progress)
}

/// Read the tree again, ignoring every stored index.
pub fn scan_fresh(path: &str, progress: Option<Arc<ScanProgress>>) -> ScanResult {
    #[cfg(windows)]
    {
        // The MFT answers any folder when the volume is readable; the walk is
        // the fallback for non-NTFS volumes and unprivileged processes.
        if let Some(result) = crate::mft::scan_mft_subtree(path, progress.clone()) {
            crate::cache::save(&result);
            return result;
        }
    }
    let result = scan_tree(path, progress);
    // Keep the walk too, so a non-elevated reopen does not pay for it again.
    crate::cache::save(&result);
    result
}

fn scan_tree(path: &str, progress: Option<Arc<ScanProgress>>) -> ScanResult {
    let started = Instant::now();
    let mut scanner = Scanner::with_progress(progress);
    let root_modified = std::fs::metadata(path)
        .ok()
        .map(|metadata| modified_seconds(&metadata))
        .unwrap_or(0);
    let root = scanner.walk(Path::new(path), root_modified);
    let skipped = std::mem::take(&mut scanner.skipped);
    ScanResult {
        total: root.size,
        allocated: 0,
        volume_used: None,
        root,
        files: scanner.files,
        dirs: scanner.dirs,
        errors: scanner.errors,
        truncated: false,
        skipped,
        source_mft: false,
        elapsed: started.elapsed(),
        index_age: None,
        extensions: scanner.extensions(),
        largest_files: scanner.largest_files(),
        oldest_files: scanner.oldest_files(),
        journal: None,
        sparse: 0,
        compressed: 0,
        streams: 0,
        cached: false,
    }
}

/// A self-contained ScanResult for one folder taken out of a bigger tree.
pub(crate) fn subtree_result(root: ScanNode) -> ScanResult {
    let mut totals = TreeTotals::default();
    tally_tree(&root, &mut totals);
    let mut extensions: Vec<ExtensionStat> = totals
        .extensions
        .into_iter()
        .map(|(extension, (size, files))| ExtensionStat {
            extension,
            size,
            files,
        })
        .collect();
    extensions.sort_by(|a, b| b.size.cmp(&a.size));
    let mut largest_files: Vec<FileStat> = totals
        .largest
        .into_iter()
        .map(|Reverse((size, name, path, modified))| FileStat {
            name,
            path,
            size,
            modified,
        })
        .collect();
    largest_files.sort_by(|a, b| b.size.cmp(&a.size));
    let mut oldest_files: Vec<FileStat> = totals
        .oldest
        .into_iter()
        .map(|(modified, name, path, size)| FileStat {
            name,
            path,
            size,
            modified,
        })
        .collect();
    oldest_files.sort_by(|a, b| a.modified.cmp(&b.modified));
    let files = root.files;
    ScanResult {
        total: root.size,
        allocated: root.allocated,
        volume_used: None,
        root,
        files,
        dirs: totals.dirs,
        errors: 0,
        truncated: false,
        skipped: Vec::new(),
        source_mft: true,
        elapsed: Duration::ZERO,
        index_age: None,
        extensions,
        largest_files,
        oldest_files,
        journal: None,
        sparse: 0,
        compressed: 0,
        streams: 0,
        cached: true,
    }
}

#[derive(Default)]
struct TreeTotals {
    files: u64,
    dirs: u64,
    extensions: BTreeMap<String, (u64, u64)>,
    largest: BinaryHeap<Reverse<(u64, String, String, u64)>>,
    oldest: BinaryHeap<(u64, String, String, u64)>,
}

fn tally_tree(node: &ScanNode, totals: &mut TreeTotals) {
    if node.is_dir {
        totals.dirs += 1;
        for child in &node.children {
            tally_tree(child, totals);
        }
        return;
    }
    totals.files += 1;
    let extension = Path::new(&node.name)
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_else(|| "(none)".to_string());
    let stat = totals.extensions.entry(extension).or_insert((0, 0));
    stat.0 = stat.0.saturating_add(node.size);
    stat.1 += 1;
    let largest = Reverse((node.size, node.name.clone(), node.path.clone(), 0));
    if totals.largest.len() < MAX_LARGEST_FILES
        || totals
            .largest
            .peek()
            .is_some_and(|smallest| smallest.0.0 < largest.0.0)
    {
        totals.largest.push(largest);
        if totals.largest.len() > MAX_LARGEST_FILES {
            totals.largest.pop();
        }
    }
    let oldest_value = (0u64, node.name.clone(), node.path.clone(), node.size);
    if totals.oldest.len() < MAX_LARGEST_FILES
        || totals
            .oldest
            .peek()
            .is_some_and(|newest| newest.0 > oldest_value.0)
    {
        totals.oldest.push(oldest_value);
        if totals.oldest.len() > MAX_LARGEST_FILES {
            totals.oldest.pop();
        }
    }
}

struct Scanner {
    files: u64,
    dirs: u64,
    errors: u64,
    progress: Option<Arc<ScanProgress>>,
    skipped: Vec<String>,
    extensions: BTreeMap<String, (u64, u64)>,
    largest: BinaryHeap<Reverse<(u64, String, String, u64)>>,
    /// Max-heap by age so the newest entries are evicted first.
    oldest: BinaryHeap<(u64, String, String, u64)>,
}

/// One top-level subtree walked on its own thread.
struct ScanPart {
    node: ScanNode,
    files: u64,
    dirs: u64,
    errors: u64,
    skipped: Vec<String>,
    extensions: BTreeMap<String, (u64, u64)>,
    largest: BinaryHeap<Reverse<(u64, String, String, u64)>>,
    oldest: BinaryHeap<(u64, String, String, u64)>,
}

impl Scanner {
    fn new() -> Self {
        Self {
            files: 0,
            dirs: 0,
            errors: 0,
            progress: None,
            skipped: Vec::new(),
            extensions: BTreeMap::new(),
            largest: BinaryHeap::new(),
            oldest: BinaryHeap::new(),
        }
    }

    fn with_progress(progress: Option<Arc<ScanProgress>>) -> Self {
        Self {
            progress,
            ..Self::new()
        }
    }

    /// Walk one directory. Child folders are handed to other threads at every
    /// level, since folder IO is what dominates.
    fn walk(&mut self, path: &Path, modified: u64) -> ScanNode {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string_lossy().to_string());
        let mut node = ScanNode {
            name,
            path: path.to_string_lossy().to_string(),
            size: 0,
            allocated: 0,
            files: 0,
            dirs: 0,
            modified,
            is_dir: true,
            children: Vec::new(),
            omitted: 0,
        };
        let read_dir = match std::fs::read_dir(path) {
            Ok(read_dir) => read_dir,
            Err(_) => {
                self.errors += 1;
                if self.skipped.len() < 64 {
                    self.skipped.push(path.to_string_lossy().to_string());
                }
                return node;
            }
        };
        self.dirs += 1;
        if let Some(progress) = &self.progress {
            progress.dirs.fetch_add(1, Ordering::Relaxed);
        }

        let mut children = Vec::new();
        let mut child_dirs = Vec::new();
        // Files are only kept as rows for the biggest few of a folder, so
        // they are collected cheaply and materialized after the cap.
        let mut file_candidates: Vec<(u64, u64, std::ffi::OsString)> = Vec::new();
        for entry in read_dir {
            let Ok(entry) = entry else {
                self.errors += 1;
                continue;
            };
            // One metadata call per entry: it gives the type and, on Windows,
            // the reparse attribute, so links are skipped without a second stat.
            let Ok(metadata) = entry.metadata() else {
                self.errors += 1;
                continue;
            };
            if is_reparse(&metadata) {
                continue;
            }
            let child_modified = modified_seconds(&metadata);
            let file_name = entry.file_name();
            if metadata.is_dir() {
                child_dirs.push((path.join(&file_name), child_modified));
            } else {
                let size = metadata.len();
                let modified = child_modified;
                self.files += 1;
                if let Some(progress) = &self.progress {
                    progress.files.fetch_add(1, Ordering::Relaxed);
                    progress.bytes.fetch_add(size, Ordering::Relaxed);
                }
                node.size = node.size.saturating_add(size);
                node.files += 1;
                self.record_extension(&file_name, size);
                // A path is only built for the few entries that survive.
                if self.wants_largest(size) {
                    self.push_largest(
                        size,
                        file_name.to_string_lossy().to_string(),
                        path.join(&file_name).to_string_lossy().to_string(),
                        modified,
                    );
                }
                if self.wants_oldest(modified) {
                    self.push_oldest(
                        modified,
                        file_name.to_string_lossy().to_string(),
                        path.join(&file_name).to_string_lossy().to_string(),
                        size,
                    );
                }
                file_candidates.push((size, modified, file_name));
            }
        }

        if file_candidates.len() > MAX_CHILDREN {
            file_candidates.sort_unstable_by(|a, b| b.0.cmp(&a.0));
            node.omitted += file_candidates.len() - MAX_CHILDREN;
            file_candidates.truncate(MAX_CHILDREN);
        }
        for (size, modified, name) in file_candidates {
            push_child(
                &mut children,
                &mut node.omitted,
                ScanNode {
                    path: path.join(&name).to_string_lossy().to_string(),
                    name: name.to_string_lossy().to_string(),
                    size,
                    allocated: 0,
                    files: 1,
                    dirs: 0,
                    modified,
                    is_dir: false,
                    children: Vec::new(),
                    omitted: 0,
                },
            );
        }

        if child_dirs.len() > 1 {
            self.merge_parallel(&mut node, &mut children, child_dirs);
        } else {
            for (child_path, child_modified) in child_dirs {
                let child = self.walk(&child_path, child_modified);
                node.size = node.size.saturating_add(child.size);
                node.files = node.files.saturating_add(child.files);
                node.dirs = node.dirs.saturating_add(1).saturating_add(child.dirs);
                push_child(&mut children, &mut node.omitted, child);
            }
        }

        children.sort_by(|a, b| b.size.cmp(&a.size));
        if children.len() > MAX_CHILDREN {
            node.omitted += children.len() - MAX_CHILDREN;
            children.truncate(MAX_CHILDREN);
        }
        node.children = children;
        node
    }

    fn merge_parallel(
        &mut self,
        node: &mut ScanNode,
        children: &mut Vec<ScanNode>,
        child_dirs: Vec<(PathBuf, u64)>,
    ) {
        let parts: Vec<ScanPart> = child_dirs
            .par_iter()
            .map(|(child_path, child_modified)| {
                let mut scanner = Scanner::with_progress(self.progress.clone());
                let child = scanner.walk(child_path, *child_modified);
                ScanPart {
                    node: child,
                    files: scanner.files,
                    dirs: scanner.dirs,
                    errors: scanner.errors,
                    skipped: scanner.skipped,
                    extensions: scanner.extensions,
                    largest: scanner.largest,
                    oldest: scanner.oldest,
                }
            })
            .collect();
        for part in parts {
            node.size = node.size.saturating_add(part.node.size);
            node.files = node.files.saturating_add(part.node.files);
            if part.node.is_dir {
                node.dirs = node.dirs.saturating_add(1).saturating_add(part.node.dirs);
            }
            push_child(children, &mut node.omitted, part.node);
            self.files += part.files;
            self.dirs += part.dirs;
            self.errors += part.errors;
            for path in part.skipped {
                if self.skipped.len() < 64 {
                    self.skipped.push(path);
                }
            }
            for (extension, (size, count)) in part.extensions {
                let entry = self.extensions.entry(extension).or_insert((0, 0));
                entry.0 = entry.0.saturating_add(size);
                entry.1 += count;
            }
            for item in part.largest {
                self.largest.push(item);
            }
            for item in part.oldest {
                self.oldest.push(item);
            }
        }
        while self.largest.len() > MAX_LARGEST_FILES {
            self.largest.pop();
        }
        while self.oldest.len() > MAX_LARGEST_FILES {
            self.oldest.pop();
        }
    }

    fn record_extension(&mut self, name: &std::ffi::OsStr, size: u64) {
        // Lowercase into a stack buffer so the common case allocates nothing.
        let extension = Path::new(name)
            .extension()
            .map(|extension| extension.to_string_lossy());
        let mut buffer = [0u8; 32];
        let key: &str = match extension.as_deref() {
            Some(raw) if raw.len() <= buffer.len() && raw.is_ascii() => {
                for (slot, byte) in buffer.iter_mut().zip(raw.bytes()) {
                    *slot = byte.to_ascii_lowercase();
                }
                std::str::from_utf8(&buffer[..raw.len()]).unwrap_or("(none)")
            }
            Some(raw) => {
                let entry = self
                    .extensions
                    .entry(raw.to_ascii_lowercase())
                    .or_insert((0, 0));
                entry.0 = entry.0.saturating_add(size);
                entry.1 += 1;
                return;
            }
            None => "(none)",
        };
        match self.extensions.get_mut(key) {
            Some(entry) => {
                entry.0 = entry.0.saturating_add(size);
                entry.1 += 1;
            }
            None => {
                self.extensions.insert(key.to_string(), (size, 1));
            }
        }
    }

    /// True when a file of this size would enter the largest list.
    fn wants_largest(&self, size: u64) -> bool {
        self.largest.len() < MAX_LARGEST_FILES
            || self
                .largest
                .peek()
                .is_some_and(|smallest| smallest.0.0 < size)
    }

    /// Keep a bounded min-heap so memory stays flat on huge trees.
    fn push_largest(&mut self, size: u64, name: String, path: String, modified: u64) {
        self.largest.push(Reverse((size, name, path, modified)));
        if self.largest.len() > MAX_LARGEST_FILES {
            self.largest.pop();
        }
    }

    /// True when a file modified at `modified` would enter the oldest list.
    fn wants_oldest(&self, modified: u64) -> bool {
        modified != 0
            && (self.oldest.len() < MAX_LARGEST_FILES
                || self.oldest.peek().is_some_and(|newest| newest.0 > modified))
    }

    /// Max-heap by age: the newest entry is evicted when the list is full.
    fn push_oldest(&mut self, modified: u64, name: String, path: String, size: u64) {
        self.oldest.push((modified, name, path, size));
        if self.oldest.len() > MAX_LARGEST_FILES {
            self.oldest.pop();
        }
    }

    fn extensions(&self) -> Vec<ExtensionStat> {
        let mut extensions: Vec<ExtensionStat> = self
            .extensions
            .iter()
            .map(|(extension, (size, files))| ExtensionStat {
                extension: extension.clone(),
                size: *size,
                files: *files,
            })
            .collect();
        extensions.sort_by(|a, b| b.size.cmp(&a.size));
        extensions
    }

    fn largest_files(&self) -> Vec<FileStat> {
        let mut files: Vec<FileStat> = self
            .largest
            .iter()
            .map(|Reverse((size, name, path, modified))| FileStat {
                name: name.clone(),
                path: path.clone(),
                size: *size,
                modified: *modified,
            })
            .collect();
        files.sort_by(|a, b| b.size.cmp(&a.size));
        files
    }

    fn oldest_files(&self) -> Vec<FileStat> {
        let mut files: Vec<FileStat> = self
            .oldest
            .iter()
            .map(|(modified, name, path, size)| FileStat {
                name: name.clone(),
                path: path.clone(),
                size: *size,
                modified: *modified,
            })
            .collect();
        files.sort_by(|a, b| a.modified.cmp(&b.modified));
        files
    }
}

/// Keep a folder's child list bounded while it is being read: trim to the
/// biggest entries once the buffer grows past a small multiple of the display
/// limit, so a folder with millions of entries never sits in memory whole.
fn push_child(children: &mut Vec<ScanNode>, omitted: &mut usize, child: ScanNode) {
    children.push(child);
    if children.len() > MAX_CHILDREN * 4 {
        children.sort_by(|a, b| b.size.cmp(&a.size));
        *omitted += children.len() - MAX_CHILDREN;
        children.truncate(MAX_CHILDREN);
    }
}

/// Unix seconds of the last modification, 0 when unavailable.
fn modified_seconds(metadata: &std::fs::Metadata) -> u64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

/// True for symlinks and Windows reparse points (junctions, mount points).
fn is_reparse(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totals_match_the_files_on_disk() {
        let root = std::env::temp_dir().join(format!("dfe-scan-{}", std::process::id()));
        let nested = root.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(root.join("a.txt"), b"12345").unwrap();
        std::fs::write(nested.join("b.txt"), b"123").unwrap();

        let result = scan(root.to_str().unwrap());

        assert_eq!(result.total, 8);
        assert_eq!(result.files, 2);
        assert!(result.dirs >= 2);
        assert_eq!(result.errors, 0);
        assert!(!result.truncated);
        let nested = result
            .root
            .children
            .iter()
            .find(|child| child.name == "nested")
            .unwrap();
        assert_eq!(nested.files, 1);
        let a_txt = result
            .root
            .children
            .iter()
            .find(|child| child.name == "a.txt")
            .unwrap();
        assert_eq!(a_txt.size, 5);
        assert_eq!(result.root.files, 2);

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_scan_exports_as_json() {
        let root = std::env::temp_dir().join(format!("dfe-scan-json-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), b"12345").unwrap();

        let result = scan_tree(root.to_str().unwrap(), None);
        let json = result.to_json();

        assert!(json.contains("\"total\": 5"));
        assert!(json.contains("\"name\": \"a.txt\""));
        assert!(json.contains("\"elapsed\":"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn extensions_and_largest_files_aggregate() {
        let root = std::env::temp_dir().join(format!("dfe-scan-ext-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("big.txt"), vec![0u8; 10]).unwrap();
        std::fs::write(root.join("small.txt"), b"123").unwrap();
        std::fs::write(root.join("data.bin"), b"12345").unwrap();
        std::fs::write(root.join("README"), b"12").unwrap();

        let result = scan(root.to_str().unwrap());

        let txt = result
            .extensions
            .iter()
            .find(|stat| stat.extension == "txt")
            .unwrap();
        assert_eq!(txt.size, 13);
        assert_eq!(txt.files, 2);
        assert!(
            result
                .extensions
                .iter()
                .any(|stat| stat.extension == "(none)")
        );
        assert_eq!(result.largest_files[0].name, "big.txt");
        assert_eq!(result.largest_files[0].size, 10);
        assert_eq!(result.largest_files.len(), 4);
        assert_eq!(result.oldest_files.len(), 4);

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    #[ignore]
    fn benchmark_repo_scan() {
        let root = std::env::var("DFE_BENCH_DIR")
            .unwrap_or_else(|_| format!("{}/../..", env!("CARGO_MANIFEST_DIR")));
        let started = Instant::now();
        let result = scan(&root);
        let elapsed = started.elapsed();
        println!(
            "benchmark: {} files, {} dirs, {}, truncated={} in {:?}",
            result.files, result.dirs, result.total, result.truncated, elapsed
        );
    }

    #[test]
    fn a_subtree_becomes_a_self_contained_result() {
        let root = ScanNode {
            name: "Inner".to_string(),
            path: "C:\\Inner".to_string(),
            size: 30,
            allocated: 4096,
            files: 2,
            dirs: 0,
            modified: 0,
            is_dir: true,
            children: vec![
                ScanNode {
                    name: "a.txt".to_string(),
                    path: "C:\\Inner\\a.txt".to_string(),
                    size: 10,
                    allocated: 0,
                    files: 1,
                    dirs: 0,
                    modified: 0,
                    is_dir: false,
                    children: Vec::new(),
                    omitted: 0,
                },
                ScanNode {
                    name: "b.txt".to_string(),
                    path: "C:\\Inner\\b.txt".to_string(),
                    size: 20,
                    allocated: 0,
                    files: 1,
                    dirs: 0,
                    modified: 0,
                    is_dir: false,
                    children: Vec::new(),
                    omitted: 0,
                },
            ],
            omitted: 0,
        };
        let result = subtree_result(root);
        assert_eq!(result.total, 30);
        assert_eq!(result.allocated, 4096);
        assert_eq!(result.files, 2);
        assert_eq!(result.dirs, 1);
        assert!(result.cached);
        assert!(result.source_mft);
        assert_eq!(result.extensions.len(), 1);
        assert_eq!(result.extensions[0].extension, "txt");
        assert_eq!(result.extensions[0].size, 30);
        assert_eq!(result.largest_files[0].size, 20);
    }
}
