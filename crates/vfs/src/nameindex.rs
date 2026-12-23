//! Per-volume name index for quick search.
//!
//! Names and paths live once in one UTF-8 arena; per entry only offsets, a
//! kind flag and a size are kept. A drive is read once from the NTFS `$MFT`
//! when the volume is readable, otherwise by a parallel folder walk, then
//! persisted under the app data dir so a restart is a file read.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rayon::prelude::*;

const MAGIC: &[u8; 8] = b"DFENIDX1";
const ROOT_RECORD: u64 = 5;

/// One finished file or folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameHit {
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
}

/// Shared, cheap progress for a build running on worker threads.
#[derive(Debug, Default)]
pub struct IndexProgress {
    count: AtomicU64,
    phase: Mutex<String>,
}

impl IndexProgress {
    pub fn count(&self) -> u64 {
        self.count.load(Ordering::Relaxed)
    }

    pub fn phase(&self) -> String {
        self.phase
            .lock()
            .map(|phase| phase.clone())
            .unwrap_or_default()
    }

    pub fn set_phase(&self, phase: impl Into<String>) {
        if let Ok(mut current) = self.phase.lock() {
            *current = phase.into();
        }
    }

    fn bump(&self) {
        self.count.fetch_add(1, Ordering::Relaxed);
    }
}

/// The struct-of-arrays index for one volume.
#[derive(Debug, Clone, Default)]
pub struct NameIndex {
    root: String,
    built_ms: u64,
    journal_id: u64,
    next_usn: i64,
    arena: Vec<u8>,
    path_start: Vec<u32>,
    path_len: Vec<u32>,
    name_start: Vec<u32>,
    flags: Vec<u8>,
    sizes: Vec<u64>,
}

impl NameIndex {
    pub fn new(root: &str) -> Self {
        Self {
            root: root.to_string(),
            ..Default::default()
        }
    }

    pub fn root(&self) -> &str {
        &self.root
    }

    pub fn len(&self) -> usize {
        self.path_start.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn built_ms(&self) -> u64 {
        self.built_ms
    }

    pub fn journal_mark(&self) -> (u64, i64) {
        (self.journal_id, self.next_usn)
    }

    pub fn set_journal_mark(&mut self, id: u64, next_usn: i64) {
        self.journal_id = id;
        self.next_usn = next_usn;
    }

    fn push(&mut self, path: &str, is_dir: bool, size: u64) {
        let Some(name) = Path::new(path)
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
        else {
            return;
        };
        let start = self.arena.len();
        if start > u32::MAX as usize || path.len() > u32::MAX as usize {
            return;
        }
        self.arena.extend_from_slice(path.as_bytes());
        self.path_start.push(start as u32);
        self.path_len.push(path.len() as u32);
        self.name_start
            .push((start + path.len() - name.len()) as u32);
        self.flags.push(u8::from(is_dir));
        self.sizes.push(size);
    }

    /// The full path of entry `index`.
    pub fn path(&self, index: usize) -> &str {
        let start = self.path_start[index] as usize;
        let end = start + self.path_len[index] as usize;
        std::str::from_utf8(&self.arena[start..end]).unwrap_or("")
    }

    /// The file or folder name of entry `index`.
    pub fn name(&self, index: usize) -> &str {
        let start = self.name_start[index] as usize;
        let end = self.path_start[index] as usize + self.path_len[index] as usize;
        std::str::from_utf8(&self.arena[start..end]).unwrap_or("")
    }

    pub fn is_dir(&self, index: usize) -> bool {
        self.flags[index] & 1 != 0
    }

    pub fn size(&self, index: usize) -> u64 {
        self.sizes[index]
    }

    /// Rank the whole volume by name and return the best `limit` hits.
    pub fn search(&self, query: &str, limit: usize) -> Vec<NameHit> {
        self.search_counted(query, limit).0
    }

    /// Like [`search`], also reporting how many entries matched in total.
    pub fn search_counted(&self, query: &str, limit: usize) -> (Vec<NameHit>, usize) {
        self.search_page(query, 0, limit)
    }

    /// One page of ranked hits, with the total match count. `offset` skips
    /// the best-ranked matches before the page.
    pub fn search_page(&self, query: &str, offset: usize, limit: usize) -> (Vec<NameHit>, usize) {
        let query = query.trim();
        if query.is_empty() || limit == 0 {
            return (Vec::new(), 0);
        }
        let mut scored: Vec<(i32, usize)> = Vec::new();
        for index in 0..self.len() {
            if let Some(score) = dfe_core::nameindex::name_score(self.name(index), query) {
                scored.push((score, index));
            }
        }
        let matches = scored.len();
        scored.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| self.name(a.1).len().cmp(&self.name(b.1).len()))
                .then_with(|| self.name(a.1).cmp(self.name(b.1)))
        });
        let hits = scored
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|(_, index)| NameHit {
                path: self.path(index).to_string(),
                is_dir: self.is_dir(index),
                size: self.size(index),
            })
            .collect();
        (hits, matches)
    }

    /// Write the index as one compact little-endian file, atomically.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let mut out: Vec<u8> =
            Vec::with_capacity(self.arena.len() + self.len() * 25 + self.root.len() + 64);
        out.extend_from_slice(MAGIC);
        put_u32(&mut out, self.root.len() as u32);
        out.extend_from_slice(self.root.as_bytes());
        put_u64(&mut out, self.built_ms);
        put_u64(&mut out, self.journal_id);
        put_u64(&mut out, self.next_usn as u64);
        put_u64(&mut out, self.len() as u64);
        put_u64(&mut out, self.arena.len() as u64);
        for index in 0..self.len() {
            put_u32(&mut out, self.path_start[index]);
            put_u32(&mut out, self.path_len[index]);
            put_u32(&mut out, self.name_start[index]);
        }
        out.extend_from_slice(&self.flags);
        for size in &self.sizes {
            put_u64(&mut out, *size);
        }
        out.extend_from_slice(&self.arena);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temp = path.with_extension("idx.tmp");
        fs::write(&temp, &out)?;
        fs::rename(&temp, path)
    }

    pub fn load(path: &Path) -> Option<Self> {
        let bytes = fs::read(path).ok()?;
        let mut cursor = Cursor {
            bytes: &bytes,
            at: 0,
        };
        if cursor.take(8)? != MAGIC {
            return None;
        }
        let root_len = cursor.u32()? as usize;
        let root = String::from_utf8(cursor.take(root_len)?.to_vec()).ok()?;
        let built_ms = cursor.u64()?;
        let journal_id = cursor.u64()?;
        let next_usn = cursor.u64()? as i64;
        let count = cursor.u64()? as usize;
        let arena_len = cursor.u64()? as usize;
        let mut index = NameIndex {
            root,
            built_ms,
            journal_id,
            next_usn,
            arena: Vec::new(),
            path_start: Vec::with_capacity(count),
            path_len: Vec::with_capacity(count),
            name_start: Vec::with_capacity(count),
            flags: Vec::with_capacity(count),
            sizes: Vec::with_capacity(count),
        };
        for _ in 0..count {
            index.path_start.push(cursor.u32()?);
            index.path_len.push(cursor.u32()?);
            index.name_start.push(cursor.u32()?);
        }
        index.flags = cursor.take(count)?.to_vec();
        for _ in 0..count {
            index.sizes.push(cursor.u64()?);
        }
        index.arena = cursor.take(arena_len)?.to_vec();
        // Every offset must stay inside the arena: a damaged file is no index.
        for position in 0..count {
            let start = index.path_start[position] as usize;
            let end = start.checked_add(index.path_len[position] as usize)?;
            if end > index.arena.len() || index.name_start[position] as usize > end {
                return None;
            }
        }
        Some(index)
    }
}

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(count)?;
        let slice = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(slice)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
}

/// Where a volume's index lives, next to the scan cache.
pub fn index_path(root: &str) -> Option<PathBuf> {
    let key = root
        .trim_end_matches(['\\', '/'])
        .chars()
        .take(48)
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect::<String>();
    Some(
        crate::data_dir()?
            .join("name-index")
            .join(format!("{key}.idx")),
    )
}

/// Load the stored index for a volume, building and saving it when missing or
/// when the NTFS journal moved since it was written.
pub fn load_or_build(root: &str, progress: &IndexProgress) -> NameIndex {
    let current_mark = crate::mft::journal_mark(root);
    if let Some(path) = index_path(root) {
        if let Some(index) = NameIndex::load(&path) {
            let same_volume = index.root().eq_ignore_ascii_case(root);
            let unchanged = if index.journal_mark() == (0, 0) {
                // A walk index has no journal mark: trust the file.
                true
            } else {
                match current_mark {
                    Some(mark) => index.journal_mark() == (mark.id, mark.next_usn),
                    // Without volume access the journal cannot be read: trust
                    // the file, the folder watcher invalidates it while running.
                    None => true,
                }
            };
            if same_volume && unchanged {
                progress.set_phase(format!("{} loaded from disk", root.trim_end_matches('\\')));
                return index;
            }
        }
    }
    let index = build(root, progress);
    if let Some(path) = index_path(root) {
        let _ = index.save(&path);
    }
    index
}

/// Read one volume: the `$MFT` when it is readable, a folder walk otherwise.
pub fn build(root: &str, progress: &IndexProgress) -> NameIndex {
    progress.set_phase(format!("{} reading names", root.trim_end_matches('\\')));
    if let Some(entries) = crate::mft::index_entries(root) {
        let mut index = from_mft(root, entries, progress);
        if let Some(mark) = crate::mft::journal_mark(root) {
            index.set_journal_mark(mark.id, mark.next_usn);
        }
        return index;
    }
    walk(root, progress)
}

fn from_mft(
    root: &str,
    entries: Vec<crate::mft::MftNameEntry>,
    progress: &IndexProgress,
) -> NameIndex {
    let by_record: HashMap<u64, usize> = entries
        .iter()
        .enumerate()
        .map(|(position, entry)| (entry.record, position))
        .collect();
    let mut paths: HashMap<u64, String> = HashMap::new();
    paths.insert(ROOT_RECORD, root.trim_end_matches(['\\', '/']).to_string());
    let mut index = NameIndex::new(root);
    for entry in &entries {
        if let Some(path) = resolve_path(entry.record, &by_record, &entries, &mut paths, root) {
            index.push(&path, entry.is_dir, entry.size);
        }
        progress.bump();
    }
    index.built_ms = now_ms();
    index
}

fn resolve_path(
    record: u64,
    by_record: &HashMap<u64, usize>,
    entries: &[crate::mft::MftNameEntry],
    paths: &mut HashMap<u64, String>,
    root: &str,
) -> Option<String> {
    if let Some(path) = paths.get(&record) {
        return Some(path.clone());
    }
    let mut chain = Vec::new();
    let mut current = record;
    let anchor = loop {
        if let Some(path) = paths.get(&current) {
            break path.clone();
        }
        if current == ROOT_RECORD {
            break root.trim_end_matches(['\\', '/']).to_string();
        }
        let Some(&position) = by_record.get(&current) else {
            return None;
        };
        if entries[position].parent == current {
            return None;
        }
        chain.push(current);
        current = entries[position].parent;
        if chain.len() > 1024 {
            return None;
        }
    };
    let mut base = anchor;
    while let Some(record) = chain.pop() {
        let position = by_record[&record];
        if base.ends_with('\\') {
            base.push_str(&entries[position].name);
        } else {
            base.push('\\');
            base.push_str(&entries[position].name);
        }
        paths.insert(record, base.clone());
    }
    paths.get(&record).cloned()
}

fn walk(root: &str, progress: &IndexProgress) -> NameIndex {
    progress.set_phase(format!("{} walking folders", root.trim_end_matches('\\')));
    let shared = Mutex::new(NameIndex::new(root));
    walk_into(Path::new(root), &shared, progress, 0);
    let mut index = shared
        .into_inner()
        .unwrap_or_else(|poison| poison.into_inner());
    index.built_ms = now_ms();
    index
}

/// Deepest folder chain a walk follows. Junctions are skipped anyway; this is
/// the belt to that suspenders.
const MAX_WALK_DEPTH: usize = 128;

fn walk_into(dir: &Path, shared: &Mutex<NameIndex>, progress: &IndexProgress, depth: usize) {
    if depth >= MAX_WALK_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = Vec::new();
    {
        let mut index = shared.lock().unwrap_or_else(|poison| poison.into_inner());
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            let metadata = entry.metadata().ok();
            // Junctions and other reparse points look like ordinary folders
            // and can point back up the tree: never follow them.
            if metadata.as_ref().is_some_and(is_reparse_point) {
                continue;
            }
            let path = entry.path();
            let size = metadata.map(|metadata| metadata.len()).unwrap_or(0);
            index.push(&path.to_string_lossy(), file_type.is_dir(), size);
            progress.bump();
            if file_type.is_dir() {
                children.push(path);
            }
        }
    }
    children
        .par_iter()
        .for_each(|child| walk_into(child, shared, progress, depth + 1));
}

fn is_reparse_point(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        let _ = metadata;
        false
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dfe-nameindex-{name}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("holiday.png"), b"x").unwrap();
        fs::write(dir.join("sub").join("report.pdf"), b"xx").unwrap();
        dir
    }

    #[test]
    fn a_walk_indexes_files_and_folders() {
        let dir = scratch("walk");
        let progress = IndexProgress::default();
        let index = build(&dir.to_string_lossy(), &progress);
        assert_eq!(index.len(), 3);
        assert_eq!(progress.count(), 3);
        let hits = index.search("report", 10);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].path.ends_with("report.pdf"));
        assert!(!hits[0].is_dir);
        let folders = index.search("sub", 10);
        assert!(folders.iter().any(|hit| hit.is_dir));
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn junction_loops_are_not_followed() {
        let dir = scratch("junction");
        let real = dir.join("real");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("a.txt"), b"x").unwrap();
        let link = dir.join("loop");
        let created = crate::hidden_command("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&real)
            .status()
            .map(|status| status.success())
            .unwrap_or(false);
        if !created {
            let _ = fs::remove_dir_all(&dir);
            return;
        }
        let progress = IndexProgress::default();
        let index = build(&dir.to_string_lossy(), &progress);
        // `real\a.txt` once; the junction back to `real` is never followed.
        assert!(index.len() <= 5, "walked {} entries", index.len());
        let _ = fs::remove_dir(&link);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_index_round_trips_through_disk() {
        let dir = scratch("save");
        let progress = IndexProgress::default();
        let index = build(&dir.to_string_lossy(), &progress);
        let path = dir.join("index.idx");
        index.save(&path).unwrap();
        let loaded = NameIndex::load(&path).unwrap();
        assert_eq!(loaded.len(), index.len());
        assert_eq!(loaded.search("holiday", 10), index.search("holiday", 10));
        assert_eq!(loaded.root(), index.root());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_file_is_not_an_index() {
        let dir = scratch("damaged");
        let path = dir.join("index.idx");
        fs::write(&path, b"DFENIDX1garbage").unwrap();
        assert!(NameIndex::load(&path).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn search_ranks_exact_names_first() {
        let mut index = NameIndex::new(r"C:\");
        index.push(r"C:\notes.txt", false, 1);
        index.push(r"C:\my-notes.txt", false, 2);
        index.push(r"C:\notes", true, 0);
        let hits = index.search("notes", 10);
        assert_eq!(hits[0].path, r"C:\notes");
        assert_eq!(hits[1].path, r"C:\notes.txt");
        assert!(hits.len() == 3);
        let (hits, total) = index.search_counted("notes", 2);
        assert_eq!(hits.len(), 2);
        assert_eq!(total, 3);
        let (second, total) = index.search_page("notes", 2, 1);
        assert_eq!(second.len(), 1);
        assert_eq!(total, 3);
        assert_eq!(second[0].path, r"C:\my-notes.txt");
    }
}
