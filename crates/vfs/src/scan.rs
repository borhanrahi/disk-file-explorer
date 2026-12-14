//! Recursive folder scan used by the disk usage view.
//!
//! The walk is deliberately conservative: it never follows symlinks or Windows
//! reparse points (so junctions cannot loop), keeps a global entry budget, and
//! only retains the largest children of each folder. Totals stay correct even
//! when a folder's child list is trimmed.

use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct ScanNode {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub is_dir: bool,
    pub children: Vec<ScanNode>,
    /// Children dropped from `children` because the folder was huge.
    pub omitted: usize,
}

#[derive(Clone, Debug)]
pub struct ScanResult {
    pub root: ScanNode,
    pub files: u64,
    pub dirs: u64,
    pub total: u64,
    pub errors: u64,
    pub truncated: bool,
    pub elapsed: Duration,
}

const MAX_ENTRIES: usize = 200_000;
const MAX_CHILDREN: usize = 128;

pub fn scan(path: &str) -> ScanResult {
    let started = Instant::now();
    let mut budget = MAX_ENTRIES;
    let mut files = 0;
    let mut dirs = 0;
    let mut errors = 0;
    let mut truncated = false;

    let root = walk(
        Path::new(path),
        &mut budget,
        &mut files,
        &mut dirs,
        &mut errors,
        &mut truncated,
    );
    let total = root.size;
    ScanResult {
        root,
        files,
        dirs,
        total,
        errors,
        truncated,
        elapsed: started.elapsed(),
    }
}

fn walk(
    path: &Path,
    budget: &mut usize,
    files: &mut u64,
    dirs: &mut u64,
    errors: &mut u64,
    truncated: &mut bool,
) -> ScanNode {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string());
    let mut node = ScanNode {
        name,
        path: path.to_string_lossy().to_string(),
        size: 0,
        is_dir: true,
        children: Vec::new(),
        omitted: 0,
    };
    let read_dir = match std::fs::read_dir(path) {
        Ok(read_dir) => read_dir,
        Err(_) => {
            *errors += 1;
            return node;
        }
    };
    *dirs += 1;

    let mut children = Vec::new();
    for entry in read_dir {
        if *budget == 0 {
            *truncated = true;
            break;
        }
        *budget -= 1;
        let Ok(entry) = entry else {
            *errors += 1;
            continue;
        };
        let child_path = entry.path();
        if is_link(&child_path) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            *errors += 1;
            continue;
        };
        if file_type.is_dir() {
            let child = walk(&child_path, budget, files, dirs, errors, truncated);
            node.size = node.size.saturating_add(child.size);
            children.push(child);
        } else {
            match entry.metadata() {
                Ok(metadata) => {
                    *files += 1;
                    node.size = node.size.saturating_add(metadata.len());
                    children.push(ScanNode {
                        name: entry.file_name().to_string_lossy().to_string(),
                        path: child_path.to_string_lossy().to_string(),
                        size: metadata.len(),
                        is_dir: false,
                        children: Vec::new(),
                        omitted: 0,
                    });
                }
                Err(_) => *errors += 1,
            }
        }
    }

    children.sort_by(|a, b| b.size.cmp(&a.size));
    if children.len() > MAX_CHILDREN {
        node.omitted = children.len() - MAX_CHILDREN;
        children.truncate(MAX_CHILDREN);
    }
    node.children = children;
    node
}

/// True for symlinks and Windows reparse points (junctions, mount points).
fn is_link(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        std::fs::symlink_metadata(path)
            .map(|metadata| metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        std::fs::symlink_metadata(path)
            .map(|metadata| metadata.file_type().is_symlink())
            .unwrap_or(false)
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
        assert_eq!(result.root.children[0].name, "a.txt");
        assert_eq!(result.root.children[0].size, 5);
        assert_eq!(result.root.children[1].size, 3);

        std::fs::remove_dir_all(&root).unwrap();
    }
}
