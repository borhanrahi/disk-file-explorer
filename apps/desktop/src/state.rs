use std::cmp::Ordering;

use dfe_core::{DirListing, DriveInfo, EntryInfo, EntryKind, Location};
use dfe_vfs::{
    ArchiveVfs, LocalVfs, RecycleVfs, VfsProvider, home_path, is_archive_path, is_recycle_path,
    known_locations, list_drives,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Modified,
    Type,
    Size,
    Created,
    Extension,
    Path,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    List,
    Grid,
}

pub struct Tab {
    pub title: String,
    pub history: Vec<String>,
    pub index: usize,
    pub listing: Option<DirListing>,
    pub error: Option<String>,
}

impl Tab {
    pub fn new(path: String) -> Self {
        let title = title_for(&path);
        Self {
            title,
            history: vec![path],
            index: 0,
            listing: None,
            error: None,
        }
    }

    pub fn current_path(&self) -> &str {
        self.history.get(self.index).map(String::as_str).unwrap_or("C:\\")
    }

    pub fn load(&mut self) -> Result<(), String> {
        let path = self.current_path().to_string();
        let result = if is_recycle_path(&path) {
            RecycleVfs.list(&path)
        } else if is_archive_path(&path) {
            ArchiveVfs.list(&path)
        } else {
            LocalVfs.list(&path)
        };
        match result {
            Ok(listing) => {
                self.title = title_for(&listing.path);
                self.listing = Some(listing);
                self.error = None;
                Ok(())
            }
            Err(error) => {
                self.error = Some(error.to_string());
                Err(error.to_string())
            }
        }
    }

    pub fn navigate(&mut self, path: String) {
        self.history.truncate(self.index + 1);
        if self.history.last().map(String::as_str) != Some(path.as_str()) {
            self.history.push(path);
        }
        self.index = self.history.len() - 1;
        let _ = self.load();
    }

    pub fn back(&mut self) {
        if self.index > 0 {
            self.index -= 1;
            let _ = self.load();
        }
    }

    pub fn forward(&mut self) {
        if self.index + 1 < self.history.len() {
            self.index += 1;
            let _ = self.load();
        }
    }

    pub fn up(&mut self) {
        if let Some(parent) = self.listing.as_ref().and_then(|listing| listing.parent.clone()) {
            self.navigate(parent);
        }
    }
}

pub fn title_for(path: &str) -> String {
    let clean = path.trim_end_matches(['\\', '/']);
    if clean.len() == 2 && clean.ends_with(':') {
        return clean.to_uppercase();
    }
    clean
        .rsplit(['\\', '/'])
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(path)
        .to_string()
}

pub fn initial_state() -> (Vec<DriveInfo>, Vec<Location>, String, Tab) {
    let drives = list_drives();
    let locations = known_locations();
    let start = home_path()
        .or_else(|| drives.first().map(|drive| drive.mount_point.clone()))
        .unwrap_or_else(|| "C:\\".to_string());
    let mut tab = Tab::new(start);
    let _ = tab.load();
    (drives, locations, tab.current_path().to_string(), tab)
}

pub fn visible_entries(
    listing: Option<&DirListing>,
    show_hidden: bool,
    filter: &str,
    sort_key: SortKey,
    sort_dir: i8,
) -> Vec<EntryInfo> {
    let Some(listing) = listing else {
        return Vec::new();
    };
    let needle = filter.trim().to_lowercase();
    let mut entries: Vec<EntryInfo> = listing
        .entries
        .iter()
        .filter(|entry| show_hidden || !entry.hidden)
        .filter(|entry| needle.is_empty() || entry.name.to_lowercase().contains(&needle))
        .cloned()
        .collect();

    entries.sort_by(|a, b| {
        let rank = dir_rank(a).cmp(&dir_rank(b));
        if rank != Ordering::Equal {
            return rank;
        }
        let order = match sort_key {
            SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortKey::Modified => a.modified_ms.unwrap_or(0).cmp(&b.modified_ms.unwrap_or(0)),
            SortKey::Type => a
                .extension
                .cmp(&b.extension)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
            SortKey::Size => a.size.cmp(&b.size),
            SortKey::Created => a.created_ms.unwrap_or(0).cmp(&b.created_ms.unwrap_or(0)),
            SortKey::Extension => a
                .extension
                .cmp(&b.extension)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
            SortKey::Path => a.path.to_lowercase().cmp(&b.path.to_lowercase()),
        };
        if sort_dir >= 0 { order } else { order.reverse() }
    });
    entries
}

fn dir_rank(entry: &EntryInfo) -> u8 {
    if entry.kind == EntryKind::Directory { 0 } else { 1 }
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    if bytes == 0 {
        return "0 B".to_string();
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub fn format_date(ms: Option<u64>) -> String {
    let Some(ms) = ms else {
        return "—".to_string();
    };
    let secs = (ms / 1000) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year}-{month:02}-{day:02} {:02}:{:02}",
        rem / 3600,
        (rem % 3600) / 60
    )
}

/// Howard Hinnant's days-to-civil algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

pub fn split_path(path: &str) -> Vec<(String, String)> {
    let mut segments = Vec::new();
    let normalized = path.replace('/', "\\");
    let trimmed = normalized.trim_end_matches('\\');
    let mut acc = String::new();
    for part in trimmed.split('\\') {
        if part.is_empty() {
            continue;
        }
        if acc.is_empty() {
            acc.push_str(part);
            if part.ends_with(':') {
                acc.push('\\');
            }
        } else {
            if !acc.ends_with('\\') {
                acc.push('\\');
            }
            acc.push_str(part);
        }
        segments.push((part.to_string(), acc.clone()));
    }
    segments
}

#[cfg(test)]
mod tests {
    use super::*;
    use dfe_core::{DirListing, EntryInfo, EntryKind};

    fn entry(name: &str, kind: EntryKind, size: u64) -> EntryInfo {
        EntryInfo {
            name: name.to_string(),
            path: format!("C:\\test\\{name}"),
            kind,
            size,
            modified_ms: Some(0),
            created_ms: None,
            extension: name.rsplit_once('.').map(|(_, ext)| ext.to_lowercase()),
            hidden: false,
            readonly: false,
            symlink: false,
        }
    }

    #[test]
    fn bytes_use_binary_units() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1024), "1.0 KB");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(1024 * 1024), "1.0 MB");
    }

    #[test]
    fn path_segments_rebuild_the_full_path() {
        let segments = split_path("C:\\Users\\Triangle\\Documents");
        assert_eq!(
            segments,
            vec![
                ("C:".to_string(), "C:\\".to_string()),
                ("Users".to_string(), "C:\\Users".to_string()),
                ("Triangle".to_string(), "C:\\Users\\Triangle".to_string()),
                (
                    "Documents".to_string(),
                    "C:\\Users\\Triangle\\Documents".to_string()
                ),
            ]
        );
    }

    #[test]
    fn titles_come_from_the_last_segment() {
        assert_eq!(title_for("C:\\Users\\Triangle"), "Triangle");
        assert_eq!(title_for("C:\\"), "C:");
        assert_eq!(title_for("D:"), "D:");
    }

    #[test]
    fn dates_are_utc_and_stable() {
        assert_eq!(format_date(Some(0)), "1970-01-01 00:00");
        assert_eq!(format_date(None), "—");
    }

    #[test]
    fn folders_sort_first_and_filters_apply() {
        let listing = DirListing {
            path: "C:\\test".into(),
            parent: None,
            entries: vec![
                entry("beta.txt", EntryKind::File, 2),
                entry("Alpha", EntryKind::Directory, 0),
                entry("gamma.rs", EntryKind::File, 3),
            ],
            read_errors: 0,
        };
        let all = visible_entries(Some(&listing), true, "", SortKey::Name, 1);
        assert_eq!(
            all.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(),
            vec!["Alpha", "beta.txt", "gamma.rs"]
        );
        let filtered = visible_entries(Some(&listing), true, "ga", SortKey::Name, 1);
        assert_eq!(
            filtered
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            vec!["gamma.rs"]
        );
    }
}
