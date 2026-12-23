//! Disk analyzer snapshots: keep a scan summary on disk and diff against it later.
//!
//! One snapshot per scanned root, stored under the user's local data directory as
//! plain tab-separated text (no serde dependency). Folder entries are capped so a
//! snapshot of a huge tree stays a few megabytes at most.

use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::scan::{ScanNode, ScanResult};

const MAX_FOLDERS: usize = 20_000;

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub root: String,
    pub total: u64,
    pub files: u64,
    pub dirs: u64,
    /// Unix seconds when the scan was taken.
    pub taken: u64,
    /// Folder path and size, largest first.
    pub folders: Vec<(String, u64)>,
}

#[derive(Clone, Debug)]
pub struct FolderDelta {
    pub path: String,
    pub before: u64,
    pub after: u64,
}

impl FolderDelta {
    pub fn delta(&self) -> i64 {
        self.after as i64 - self.before as i64
    }
}

/// Capture a scan result as a snapshot of `root`.
pub fn from_scan(scan: &ScanResult, root: &str) -> Snapshot {
    let mut folders = Vec::new();
    collect_folders(&scan.root, &mut folders);
    folders.sort_by(|a, b| b.1.cmp(&a.1));
    folders.truncate(MAX_FOLDERS);
    Snapshot {
        root: root.to_string(),
        total: scan.total,
        files: scan.files,
        dirs: scan.dirs,
        taken: now_seconds(),
        folders,
    }
}

/// Load the last snapshot saved for `root`, if any.
pub fn load(root: &str) -> Option<Snapshot> {
    let path = snapshot_file(root)?;
    let text = std::fs::read_to_string(path).ok()?;
    parse(&text)
}

/// Save `snapshot`, replacing any earlier snapshot for the same root.
pub fn save(snapshot: &Snapshot) -> io::Result<()> {
    let path = snapshot_file(&snapshot.root)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no local data directory"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut text = String::from("dfe-snapshot\t1\n");
    text.push_str(&format!("root\t{}\n", snapshot.root));
    text.push_str(&format!("total\t{}\n", snapshot.total));
    text.push_str(&format!("files\t{}\n", snapshot.files));
    text.push_str(&format!("dirs\t{}\n", snapshot.dirs));
    text.push_str(&format!("taken\t{}\n", snapshot.taken));
    for (path, size) in &snapshot.folders {
        text.push_str(&format!("folder\t{size}\t{path}\n"));
    }
    std::fs::write(path, text)
}

/// Folder-level changes between two snapshots, biggest absolute change first.
pub fn diff(before: &Snapshot, after: &Snapshot) -> Vec<FolderDelta> {
    let mut sizes: HashMap<&str, (u64, u64)> = HashMap::new();
    for (path, size) in &before.folders {
        sizes.entry(path).or_insert((0, 0)).0 = *size;
    }
    for (path, size) in &after.folders {
        sizes.entry(path).or_insert((0, 0)).1 = *size;
    }
    let mut deltas: Vec<FolderDelta> = sizes
        .into_iter()
        .filter(|(_, (before, after))| before != after)
        .map(|(path, (before, after))| FolderDelta {
            path: path.to_string(),
            before,
            after,
        })
        .collect();
    deltas.sort_by(|a, b| b.delta().unsigned_abs().cmp(&a.delta().unsigned_abs()));
    deltas.truncate(50);
    deltas
}

/// Human age of a snapshot: "just now", "12 min ago", "3 h ago", "2 d ago".
pub fn format_age(taken: u64) -> String {
    let seconds = now_seconds().saturating_sub(taken);
    match seconds {
        0..=59 => "just now".to_string(),
        60..=3599 => format!("{} min ago", seconds / 60),
        3600..=86399 => format!("{} h ago", seconds / 3600),
        _ => format!("{} d ago", seconds / 86400),
    }
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

fn collect_folders(node: &ScanNode, out: &mut Vec<(String, u64)>) {
    for child in &node.children {
        if child.is_dir {
            out.push((child.path.clone(), child.size));
            collect_folders(child, out);
        }
    }
}

/// One file per root path: a readable prefix plus a stable FNV-1a hash.
fn snapshot_file(root: &str) -> Option<PathBuf> {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in root.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let mut name: String = root
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    name.truncate(48);
    let dir = dirs::data_local_dir()?.join("rustex").join("snapshots");
    Some(dir.join(format!("{name}-{hash:016x}.snap")))
}

fn parse(text: &str) -> Option<Snapshot> {
    let mut snapshot = Snapshot::default();
    let mut header = false;
    for line in text.lines() {
        let mut parts = line.split('\t');
        match parts.next()? {
            "dfe-snapshot" => header = true,
            "root" => snapshot.root = parts.next()?.to_string(),
            "total" => snapshot.total = parts.next()?.parse().ok()?,
            "files" => snapshot.files = parts.next()?.parse().ok()?,
            "dirs" => snapshot.dirs = parts.next()?.parse().ok()?,
            "taken" => snapshot.taken = parts.next()?.parse().ok()?,
            "folder" => {
                let size = parts.next()?.parse().ok()?;
                let path = parts.next()?.to_string();
                snapshot.folders.push((path, size));
            }
            _ => {}
        }
    }
    header.then_some(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(total: u64, folders: &[(&str, u64)]) -> Snapshot {
        Snapshot {
            root: "C:\\".to_string(),
            total,
            files: 1,
            dirs: 1,
            taken: 0,
            folders: folders
                .iter()
                .map(|(path, size)| (path.to_string(), *size))
                .collect(),
        }
    }

    #[test]
    fn a_snapshot_survives_a_round_trip() {
        let original = snapshot(100, &[("C:\\a", 60), ("C:\\b", 40)]);
        let text = {
            let mut text = String::from("dfe-snapshot\t1\n");
            text.push_str(&format!("root\t{}\n", original.root));
            text.push_str(&format!("total\t{}\n", original.total));
            text.push_str(&format!("files\t{}\n", original.files));
            text.push_str(&format!("dirs\t{}\n", original.dirs));
            text.push_str(&format!("taken\t{}\n", original.taken));
            for (path, size) in &original.folders {
                text.push_str(&format!("folder\t{size}\t{path}\n"));
            }
            text
        };
        let parsed = parse(&text).unwrap();
        assert_eq!(parsed.root, original.root);
        assert_eq!(parsed.total, 100);
        assert_eq!(parsed.folders, original.folders);
    }

    #[test]
    fn bodies_without_a_header_are_rejected() {
        assert!(parse("total\t1\n").is_none());
    }

    #[test]
    fn diff_reports_growth_shrink_and_new_folders() {
        let before = snapshot(100, &[("C:\\a", 60), ("C:\\b", 40), ("C:\\gone", 5)]);
        let after = snapshot(160, &[("C:\\a", 120), ("C:\\b", 30), ("C:\\new", 10)]);
        let deltas = diff(&before, &after);
        assert_eq!(deltas[0].path, "C:\\a");
        assert_eq!(deltas[0].delta(), 60);
        assert!(
            deltas
                .iter()
                .any(|delta| delta.path == "C:\\gone" && delta.delta() == -5)
        );
        assert!(
            deltas
                .iter()
                .any(|delta| delta.path == "C:\\new" && delta.delta() == 10)
        );
        assert!(
            !deltas
                .iter()
                .any(|delta| delta.path == "C:\\b" && delta.delta() == 0)
        );
    }
}
