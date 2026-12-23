//! Persistent drive index.
//!
//! The last scan of a drive is kept on disk: an `$MFT` read when the app runs
//! elevated, otherwise a walk within a file budget. The next open serves it
//! immediately and refreshes behind the view. The NTFS journal no longer gates
//! reuse, because reading it needs administrator rights and would otherwise
//! force a full walk on every open.

use std::path::PathBuf;
use std::time::Duration;

use crate::scan::{ExtensionStat, FileStat, JournalMark, ScanNode, ScanResult};

/// How long a stored index may be trusted before a refresh is due.
const CACHE_TTL_SECONDS: u64 = 600;

/// Reuse the stored scan for `path` regardless of how old it is. The UI shows
/// it at once and refreshes behind it; the journal is no longer a gate,
/// because reading it needs administrator rights and would otherwise force a
/// full walk on every open.
pub fn load_any(path: &str) -> Option<ScanResult> {
    if crate::mft::drive_root(path).is_none() {
        return None;
    }
    let file = cache_file(path)?;
    let started = std::time::Instant::now();
    let cached = decode(&std::fs::read_to_string(&file).ok()?)?;
    let key = path.trim_end_matches(['\\', '/']);
    if !cached.root.path.eq_ignore_ascii_case(key) {
        return None;
    }
    let mut result = cached;
    result.cached = true;
    // Report what this open cost, not what the scan that filled the index cost.
    result.elapsed = started.elapsed();
    result.index_age = Some(file_age_seconds(&file));
    Some(result)
}

/// Remove the stored index for `path`, and the whole-drive index when `path`
/// lives on a drive, so the next scan reads fresh data.
pub fn discard(path: &str) {
    if let Some(file) = cache_file(path) {
        let _ = std::fs::remove_file(file);
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        let drive = format!("{}:\\", &path[..2]);
        if let Some(file) = cache_file(&drive) {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// Age of a stored index file in seconds; `u64::MAX` when it cannot be read.
fn file_age_seconds(file: &std::path::Path) -> u64 {
    std::fs::metadata(file)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(u64::MAX)
}

/// Age of the stored index in seconds, when one exists.
pub fn age_seconds(path: &str) -> Option<u64> {
    let file = cache_file(path)?;
    Some(file_age_seconds(&file))
}

/// True when a stored index exists and is young enough to skip a refresh.
pub fn is_fresh(path: &str) -> bool {
    age_seconds(path).is_some_and(|age| age <= CACHE_TTL_SECONDS)
}

/// Files beyond this are not persisted: a walk tree carries one full path per
/// node, so a multi-million-file drive would write hundreds of megabytes.
const MAX_CACHED_FILES: u64 = 600_000;

/// Store a completed drive scan. `$MFT` scans are always kept; a walk is kept
/// too, within a size budget, so the next open is instant even unelevated.
pub fn save(result: &ScanResult) {
    if crate::mft::drive_root(&result.root.path).is_none() {
        return;
    }
    if !result.source_mft && result.files > MAX_CACHED_FILES {
        return;
    }
    let Some(file) = cache_file(&result.root.path) else {
        return;
    };
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // Write beside the target and rename, so a crash never leaves half a file.
    let temp = file.with_extension("tmp");
    if std::fs::write(&temp, encode(result)).is_ok() {
        let _ = std::fs::rename(&temp, &file);
    } else {
        let _ = std::fs::remove_file(&temp);
    }
}

/// Store a helper's already encoded index for `path` without decoding and
/// re-encoding the whole tree in this process.
pub fn adopt(path: &str, text: &str) -> bool {
    let Some(file) = cache_file(path) else {
        return false;
    };
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let temp = file.with_extension("tmp");
    if std::fs::write(&temp, text).is_ok() {
        std::fs::rename(&temp, &file).is_ok()
    } else {
        let _ = std::fs::remove_file(&temp);
        false
    }
}

/// Answer a folder scan from a fresh drive index, when it holds that folder.
/// The whole drive was read once; a folder is then just a subtree of it.
pub fn scan_from_drive_index(path: &str) -> Option<ScanResult> {
    let bytes = path.as_bytes();
    if bytes.len() < 3 || bytes[1] != b':' {
        return None;
    }
    let key = path.trim_end_matches(['\\', '/']);
    let drive = &path[..2];
    let index = load_any(drive)?;
    let target = find_node(&index.root, key)?.clone();
    let mut result = crate::scan::subtree_result(target);
    // The subtree is free; the file read is what this open cost.
    result.elapsed = index.elapsed;
    result.index_age = index.index_age;
    Some(result)
}

fn find_node<'a>(node: &'a ScanNode, target: &str) -> Option<&'a ScanNode> {
    if node.path.eq_ignore_ascii_case(target) {
        return Some(node);
    }
    node.children
        .iter()
        .find_map(|child| find_node(child, target))
}

pub fn load(path: &str) -> Option<ScanResult> {
    let file = cache_file(path)?;
    let text = std::fs::read_to_string(file).ok()?;
    let result = decode(&text)?;
    let key = path.trim_end_matches(['\\', '/']);
    result.root.path.eq_ignore_ascii_case(key).then_some(result)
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
    Some(
        dirs::data_local_dir()?
            .join("rustex")
            .join("scan-cache")
            .join(format!("{name}-{hash:016x}.scan")),
    )
}

pub fn encode_public(result: &ScanResult) -> String {
    encode(result)
}

pub fn decode_public(text: &str) -> Option<ScanResult> {
    decode(text)
}

fn encode(result: &ScanResult) -> String {
    let mut text = String::from("dfe-scan-cache\t1\n");
    text.push_str(&format!("root\t{}\n", escape(&result.root.path)));
    text.push_str(&format!("total\t{}\n", result.total));
    text.push_str(&format!("allocated\t{}\n", result.allocated));
    if let Some(used) = result.volume_used {
        text.push_str(&format!("volume_used\t{used}\n"));
    }
    text.push_str(&format!("files\t{}\n", result.files));
    text.push_str(&format!("dirs\t{}\n", result.dirs));
    text.push_str(&format!("truncated\t{}\n", u8::from(result.truncated)));
    text.push_str(&format!("scan_ms\t{}\n", result.elapsed.as_millis()));
    if let Some(journal) = result.journal {
        text.push_str(&format!("journal\t{}\t{}\n", journal.id, journal.next_usn));
    }
    if result.sparse > 0 {
        text.push_str(&format!("sparse\t{}\n", result.sparse));
    }
    if result.compressed > 0 {
        text.push_str(&format!("compressed\t{}\n", result.compressed));
    }
    if result.streams > 0 {
        text.push_str(&format!("streams\t{}\n", result.streams));
    }
    let mut index = 0;
    encode_node(&mut text, &result.root, 0, &mut index);
    for stat in &result.extensions {
        text.push_str(&format!(
            "ext\t{}\t{}\t{}\n",
            escape(&stat.extension),
            stat.size,
            stat.files
        ));
    }
    for file in &result.largest_files {
        text.push_str(&format!(
            "largest\t{}\t{}\t{}\n",
            file.size,
            file.modified,
            escape(&file.path)
        ));
    }
    for file in &result.oldest_files {
        text.push_str(&format!(
            "oldest\t{}\t{}\t{}\n",
            file.size,
            file.modified,
            escape(&file.path)
        ));
    }
    text
}

/// Pre-order, so every parent is written before its children.
fn encode_node(text: &mut String, node: &ScanNode, parent: usize, index: &mut usize) {
    let me = *index;
    *index += 1;
    text.push_str(&format!(
        "node\t{parent}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
        node.size,
        node.files,
        u8::from(node.is_dir),
        escape(&node.name),
        node.allocated,
        node.dirs,
        node.modified
    ));
    for child in &node.children {
        encode_node(text, child, me, index);
    }
}

struct RawNode {
    parent: usize,
    size: u64,
    files: u64,
    is_dir: bool,
    name: String,
    allocated: u64,
    dirs: u64,
    modified: u64,
}

fn decode(text: &str) -> Option<ScanResult> {
    let mut lines = text.lines();
    if lines.next()? != "dfe-scan-cache\t1" {
        return None;
    }
    let mut root_path = String::new();
    let mut total = 0u64;
    let mut allocated = 0u64;
    let mut files = 0u64;
    let mut dirs = 0u64;
    let mut truncated = false;
    let mut scan_ms = 0u64;
    let mut journal = None;
    let mut volume_used = None;
    let mut sparse = 0u64;
    let mut compressed = 0u64;
    let mut streams = 0u64;
    let mut raws: Vec<RawNode> = Vec::new();
    let mut legacy_nodes = false;
    let mut extensions = Vec::new();
    let mut largest = Vec::new();
    let mut oldest = Vec::new();

    for line in lines {
        let mut parts = line.split('\t');
        match parts.next()? {
            "root" => root_path = unescape(parts.next()?),
            "total" => total = parts.next()?.parse().ok()?,
            "allocated" => allocated = parts.next()?.parse().ok()?,
            "files" => files = parts.next()?.parse().ok()?,
            "dirs" => dirs = parts.next()?.parse().ok()?,
            "truncated" => truncated = parts.next()? == "1",
            "scan_ms" => scan_ms = parts.next()?.parse().ok()?,
            "journal" => {
                journal = Some(JournalMark {
                    id: parts.next()?.parse().ok()?,
                    next_usn: parts.next()?.parse().ok()?,
                })
            }
            "volume_used" => volume_used = Some(parts.next()?.parse().ok()?),
            "sparse" => sparse = parts.next()?.parse().ok()?,
            "compressed" => compressed = parts.next()?.parse().ok()?,
            "streams" => streams = parts.next()?.parse().ok()?,
            "node" => {
                let parent = parts.next()?.parse().ok()?;
                let size = parts.next()?.parse().ok()?;
                let files = parts.next()?.parse().ok()?;
                let is_dir = parts.next()? == "1";
                let name = unescape(parts.next()?);
                // Older cache files end the line at the name, or stop after
                // allocated; missing directory counts are rebuilt below.
                let allocated = parts
                    .next()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(0);
                let dirs = parts.next().and_then(|value| value.parse::<u64>().ok());
                let modified = parts
                    .next()
                    .and_then(|value| value.parse::<u64>().ok())
                    .unwrap_or(0);
                if dirs.is_none() {
                    legacy_nodes = true;
                }
                raws.push(RawNode {
                    parent,
                    size,
                    files,
                    is_dir,
                    name,
                    allocated,
                    dirs: dirs.unwrap_or(0),
                    modified,
                });
            }
            "ext" => extensions.push(ExtensionStat {
                extension: unescape(parts.next()?),
                size: parts.next()?.parse().ok()?,
                files: parts.next()?.parse().ok()?,
            }),
            "largest" => largest.push(file_stat(
                parts.next()?.parse().ok()?,
                parts.next()?.parse().ok()?,
                unescape(parts.next()?),
            )),
            "oldest" => oldest.push(file_stat(
                parts.next()?.parse().ok()?,
                parts.next()?.parse().ok()?,
                unescape(parts.next()?),
            )),
            _ => {}
        }
    }
    if raws.is_empty() || root_path.is_empty() {
        return None;
    }

    // Rebuild the tree from the pre-order stream using a parent stack.
    let mut stack: Vec<(usize, ScanNode)> = Vec::new();
    let mut next_index = 0usize;
    for raw in raws {
        while let Some((index, _)) = stack.last() {
            if *index == raw.parent {
                break;
            }
            let (_, node) = stack.pop()?;
            stack.last_mut()?.1.children.push(node);
        }
        stack.push((
            next_index,
            ScanNode {
                name: raw.name,
                path: String::new(),
                size: raw.size,
                allocated: raw.allocated,
                files: raw.files,
                dirs: raw.dirs,
                modified: raw.modified,
                is_dir: raw.is_dir,
                children: Vec::new(),
                omitted: 0,
            },
        ));
        next_index += 1;
    }
    while stack.len() > 1 {
        let (_, node) = stack.pop()?;
        stack.last_mut()?.1.children.push(node);
    }
    let mut root = stack.pop()?.1;
    root.name = root_path;
    assign_paths(&mut root, "");
    if legacy_nodes {
        fill_subtree_dirs(&mut root);
    }

    Some(ScanResult {
        total,
        allocated,
        volume_used,
        root,
        files,
        dirs,
        errors: 0,
        truncated,
        skipped: Vec::new(),
        source_mft: true,
        elapsed: Duration::from_millis(scan_ms),
        index_age: None,
        extensions,
        largest_files: largest,
        oldest_files: oldest,
        journal,
        sparse,
        compressed,
        streams,
        cached: false,
    })
}

/// Rebuild the descendant folder count for caches written before the field
/// existed. Visible children are all a legacy cache can offer.
fn fill_subtree_dirs(node: &mut ScanNode) -> u64 {
    if !node.is_dir {
        node.dirs = 0;
        return 0;
    }
    let mut dirs = 0u64;
    for child in &mut node.children {
        let child_dirs = fill_subtree_dirs(child);
        if child.is_dir {
            dirs = dirs.saturating_add(1).saturating_add(child_dirs);
        }
    }
    node.dirs = dirs;
    dirs
}

fn assign_paths(node: &mut ScanNode, parent: &str) {
    node.path = if parent.is_empty() {
        node.name.clone()
    } else {
        format!("{parent}\\{}", node.name)
    };
    let path = node.path.clone();
    for child in &mut node.children {
        assign_paths(child, &path);
    }
}

fn file_stat(size: u64, modified: u64, path: String) -> FileStat {
    let name = std::path::Path::new(&path)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.clone());
    FileStat {
        name,
        path,
        size,
        modified,
    }
}

fn escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
}

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(character) = chars.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scan_survives_a_round_trip() {
        let root = std::env::temp_dir().join(format!("dfe-cache-{}", std::process::id()));
        let nested = root.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(root.join("a.txt"), b"12345").unwrap();
        std::fs::write(nested.join("b.bin"), b"123").unwrap();

        let result = crate::scan(root.to_str().unwrap());
        let decoded = decode(&encode(&result)).unwrap();

        assert_eq!(decoded.total, result.total);
        assert_eq!(decoded.files, result.files);
        assert_eq!(decoded.root.dirs, result.root.dirs);
        assert_eq!(decoded.root.children.len(), result.root.children.len());
        let nested_node = decoded
            .root
            .children
            .iter()
            .find(|child| child.name == "nested")
            .unwrap();
        assert_eq!(nested_node.path, nested.to_string_lossy().to_string());
        assert_eq!(
            nested_node.children[0].path,
            nested.join("b.bin").to_string_lossy().to_string()
        );
        assert_eq!(decoded.extensions.len(), result.extensions.len());

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn names_with_separators_round_trip() {
        let value = "tab\there and \\ backslash";
        assert_eq!(unescape(&escape(value)), value);
    }

    #[test]
    fn garbage_is_rejected() {
        assert!(decode("not a cache").is_none());
        assert!(decode("dfe-scan-cache\t1\nroot\tC:\nnode\t0\t1\t1\t0\ta\n").is_some());
    }

    #[test]
    fn an_old_cache_without_folder_counts_is_rebuilt() {
        // A cache written before `dirs` and `modified` existed: the line ends
        // at the name, and the descendant folder count has to come back from
        // the visible children.
        let text = "dfe-scan-cache\t1\nroot\tC:\n\
                    node\t0\t15\t0\t1\tC:\n\
                    node\t0\t10\t0\t1\told\n\
                    node\t1\t10\t0\t1\tinner\n\
                    node\t2\t5\t1\t0\tfile.txt\n";
        let decoded = decode(text).unwrap();
        let old = &decoded.root.children[0];
        assert_eq!(old.name, "old");
        assert_eq!(old.dirs, 1);
        assert_eq!(old.children[0].dirs, 0);
        assert_eq!(old.modified, 0);
        assert_eq!(decoded.root.dirs, 2);
    }

    #[test]
    fn a_folder_is_found_inside_a_tree() {
        let root = ScanNode {
            name: "C:".to_string(),
            path: "C:".to_string(),
            size: 10,
            allocated: 0,
            files: 1,
            dirs: 1,
            modified: 0,
            is_dir: true,
            children: vec![ScanNode {
                name: "Users".to_string(),
                path: "C:\\Users".to_string(),
                size: 10,
                allocated: 0,
                files: 1,
                dirs: 0,
                modified: 0,
                is_dir: true,
                children: vec![ScanNode {
                    name: "a.txt".to_string(),
                    path: "C:\\Users\\a.txt".to_string(),
                    size: 10,
                    allocated: 0,
                    files: 1,
                    dirs: 0,
                    modified: 0,
                    is_dir: false,
                    children: Vec::new(),
                    omitted: 0,
                }],
                omitted: 0,
            }],
            omitted: 0,
        };
        assert_eq!(find_node(&root, "c:\\users\\a.txt").unwrap().size, 10);
        assert!(find_node(&root, "C:\\nope").is_none());
    }
}
