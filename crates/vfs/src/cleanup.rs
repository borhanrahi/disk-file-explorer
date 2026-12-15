//! Storage cleanup helpers: junk folder sizes, junk removal and duplicate files.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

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
            if !path.is_dir() {
                return None;
            }
            let size = dir_size(path);
            (size > 0).then(|| (location.label.clone(), location.path.clone(), size))
        })
        .collect()
}

/// Delete the contents of the junk folders (the folders themselves stay) and
/// return the bytes actually freed. Locked files are skipped.
pub fn clean_junk(locations: &[Location]) -> u64 {
    let mut freed = 0u64;
    for location in locations {
        let path = Path::new(&location.path);
        if !path.is_dir() {
            continue;
        }
        let Ok(read_dir) = std::fs::read_dir(path) else {
            continue;
        };
        for entry in read_dir.flatten() {
            let entry_path = entry.path();
            let size = if entry_path.is_dir() {
                dir_size(&entry_path)
            } else {
                entry.metadata().map(|metadata| metadata.len()).unwrap_or(0)
            };
            let removed = if entry_path.is_dir() {
                std::fs::remove_dir_all(&entry_path).is_ok()
            } else {
                std::fs::remove_file(&entry_path).is_ok()
            };
            if removed {
                freed = freed.saturating_add(size);
            }
        }
    }
    freed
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
        if size > 0 && end - index > 1 {
            let mut by_hash: HashMap<u64, Vec<String>> = HashMap::new();
            for (_, path) in &files[index..end] {
                if let Some(hash) = hash_file(Path::new(path)) {
                    by_hash.entry(hash).or_default().push(path.to_string());
                }
            }
            for (_, paths) in by_hash {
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

fn hash_file(path: &Path) -> Option<u64> {
    let metadata = std::fs::metadata(path).ok()?;
    if metadata.len() > MAX_HASH_BYTES {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).ok()?;
        if read == 0 {
            break;
        }
        for byte in &buffer[..read] {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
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
    fn junk_sizes_and_clean_respect_the_folder() {
        let root = scratch("junk");
        let junk = root.join("junk");
        std::fs::create_dir_all(junk.join("nested")).unwrap();
        std::fs::write(junk.join("nested").join("a.bin"), vec![0u8; 100]).unwrap();
        std::fs::write(junk.join("b.bin"), vec![0u8; 50]).unwrap();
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
}
