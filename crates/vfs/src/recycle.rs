//! Recycle Bin browsing: reads the Windows `$I` records that sit next to each
//! `$R` data file, so recycled items show their original name, size and
//! deletion time, and can be restored or purged.

use std::path::{Path, PathBuf};

use dfe_core::{DirListing, DriveKind, EntryInfo, EntryKind};

use crate::{VfsError, VfsProvider};

/// Pseudo path used by quick access, tabs and the address bar.
pub const RECYCLE_PATH: &str = "Recycle Bin";

/// True for the Recycle Bin folder itself.
pub fn is_recycle_path(path: &str) -> bool {
    path.trim_end_matches(['\\', '/'])
        .eq_ignore_ascii_case(RECYCLE_PATH)
}

/// True for a row listed inside the Recycle Bin.
pub fn is_inside_recycle(path: &str) -> bool {
    parse_entry(path).is_some()
}

/// Reads the Recycle Bin as a read-only folder.
pub struct RecycleVfs;

impl VfsProvider for RecycleVfs {
    fn list(&self, path: &str) -> Result<DirListing, VfsError> {
        if !is_recycle_path(path) {
            return Err(VfsError::Unsupported(format!(
                "{path} is not the Recycle Bin"
            )));
        }
        let entries = scan_items().iter().map(item_entry).collect();
        Ok(DirListing {
            path: RECYCLE_PATH.to_string(),
            parent: None,
            entries,
            read_errors: 0,
        })
    }

    fn metadata(&self, path: &str) -> Result<EntryInfo, VfsError> {
        let (drive, sid, suffix) = parse_entry(path)
            .ok_or_else(|| VfsError::Unsupported(format!("{path} is not a recycled item")))?;
        let info = info_file(drive, &sid, &suffix);
        let bytes = std::fs::read(&info).map_err(|error| VfsError::io(&info, error))?;
        let record = parse_record(&bytes)
            .ok_or_else(|| VfsError::Unsupported(format!("{path} has a damaged record")))?;
        let data = data_file(drive, &sid, &suffix);
        let meta = std::fs::metadata(&data).map_err(|error| VfsError::io(&data, error))?;
        let kind = if meta.is_dir() {
            EntryKind::Directory
        } else {
            EntryKind::File
        };
        Ok(entry_from(drive, &sid, &suffix, kind, &record))
    }

    fn open(&self, path: &str) -> Result<Box<dyn std::io::Read + Send>, VfsError> {
        let (drive, sid, suffix) = parse_entry(path)
            .ok_or_else(|| VfsError::Unsupported(format!("{path} is not a recycled item")))?;
        let data = data_file(drive, &sid, &suffix);
        let file = std::fs::File::open(&data).map_err(|error| VfsError::io(&data, error))?;
        Ok(Box::new(file))
    }
}

/// Where the recycled bytes actually live, for quick look.
pub fn disk_path(entry_path: &str) -> Option<PathBuf> {
    let (drive, sid, suffix) = parse_entry(entry_path)?;
    Some(data_file(drive, &sid, &suffix))
}

/// Where the item was before it was deleted.
pub fn original_path(entry_path: &str) -> Option<String> {
    let (drive, sid, suffix) = parse_entry(entry_path)?;
    let bytes = std::fs::read(info_file(drive, &sid, &suffix)).ok()?;
    parse_record(&bytes).map(|record| record.original)
}

/// Put the item back where it came from and drop its `$I` record.
/// Returns the destination path, which may carry a `(2)` counter on a clash.
pub fn restore_recycled(entry_path: &str) -> Result<String, String> {
    let (drive, sid, suffix) =
        parse_entry(entry_path).ok_or_else(|| "That row is not a recycled item".to_string())?;
    let info = info_file(drive, &sid, &suffix);
    let bytes =
        std::fs::read(&info).map_err(|error| format!("Could not read the record: {error}"))?;
    let record =
        parse_record(&bytes).ok_or_else(|| "The Recycle Bin record is damaged".to_string())?;
    let original = record.original.trim_end_matches(['\\', '/']).to_string();
    if original.is_empty() || !Path::new(&original).is_absolute() {
        return Err(format!("The record points at an unsafe path: {original}"));
    }
    let data = data_file(drive, &sid, &suffix);
    let is_dir = std::fs::metadata(&data)
        .map(|meta| meta.is_dir())
        .unwrap_or(false);
    let destination = available_path(Path::new(&original), is_dir);
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("Could not recreate {}: {error}", parent.display()))?;
    }
    std::fs::rename(&data, &destination)
        .map_err(|error| format!("Could not move the item back: {error}"))?;
    let _ = std::fs::remove_file(&info);
    Ok(destination.to_string_lossy().to_string())
}

/// Delete one recycled item for good, both the data and its record.
pub fn purge_recycled(entry_path: &str) -> Result<(), String> {
    let (drive, sid, suffix) =
        parse_entry(entry_path).ok_or_else(|| "That row is not a recycled item".to_string())?;
    let data = data_file(drive, &sid, &suffix);
    let info = info_file(drive, &sid, &suffix);
    clear_readonly(&data);
    crate::transfer::remove_path(&data).map_err(|error| format!("Could not delete: {error}"))?;
    let _ = std::fs::remove_file(&info);
    Ok(())
}

struct Record {
    size: u64,
    deleted_ms: Option<u64>,
    original: String,
}

struct Item {
    drive: char,
    sid: String,
    suffix: String,
    kind: EntryKind,
    record: Record,
}

fn scan_items() -> Vec<Item> {
    let mut items = Vec::new();
    for drive in crate::drives::list_drives() {
        if !matches!(drive.kind, DriveKind::Fixed | DriveKind::Removable) {
            continue;
        }
        let Some(letter) = drive
            .mount_point
            .chars()
            .next()
            .filter(|letter| letter.is_ascii_alphabetic())
        else {
            continue;
        };
        let letter = letter.to_ascii_uppercase();
        let root = PathBuf::from(format!("{letter}:\\$Recycle.Bin"));
        let Ok(sids) = std::fs::read_dir(&root) else {
            continue;
        };
        for sid_dir in sids.flatten() {
            if !sid_dir
                .file_type()
                .map(|kind| kind.is_dir())
                .unwrap_or(false)
            {
                continue;
            }
            let sid = sid_dir.file_name().to_string_lossy().to_string();
            if !sid.starts_with("S-1-") {
                continue;
            }
            // Other users' SID folders are unreadable; skip them quietly.
            let Ok(files) = std::fs::read_dir(sid_dir.path()) else {
                continue;
            };
            for file in files.flatten() {
                let name = file.file_name().to_string_lossy().to_string();
                let Some(suffix) = info_suffix(&name) else {
                    continue;
                };
                let Ok(bytes) = std::fs::read(file.path()) else {
                    continue;
                };
                let Some(record) = parse_record(&bytes) else {
                    continue;
                };
                // An `$I` with no `$R` next to it is an orphan and invisible.
                let Ok(meta) = std::fs::metadata(data_file(letter, &sid, &suffix)) else {
                    continue;
                };
                let kind = if meta.is_dir() {
                    EntryKind::Directory
                } else {
                    EntryKind::File
                };
                items.push(Item {
                    drive: letter,
                    sid: sid.clone(),
                    suffix,
                    kind,
                    record,
                });
            }
        }
    }
    items
}

fn item_entry(item: &Item) -> EntryInfo {
    entry_from(item.drive, &item.sid, &item.suffix, item.kind, &item.record)
}

fn entry_from(drive: char, sid: &str, suffix: &str, kind: EntryKind, record: &Record) -> EntryInfo {
    let trimmed = record.original.trim_end_matches(['\\', '/']);
    let name = trimmed
        .rsplit(['\\', '/'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(trimmed)
        .to_string();
    let extension = (kind == EntryKind::File)
        .then(|| {
            name.rsplit_once('.')
                .filter(|(stem, ext)| !stem.is_empty() && !ext.is_empty())
                .map(|(_, ext)| ext.to_lowercase())
        })
        .flatten();
    EntryInfo {
        name,
        path: format!("{RECYCLE_PATH}\\{drive}\\{sid}\\{suffix}"),
        kind,
        size: record.size,
        modified_ms: record.deleted_ms,
        created_ms: None,
        accessed_ms: None,
        extension,
        hidden: false,
        readonly: true,
        symlink: false,
    }
}

fn parse_entry(path: &str) -> Option<(char, String, String)> {
    let len = RECYCLE_PATH.len();
    if path.len() <= len {
        return None;
    }
    if !path.is_char_boundary(len) || !path[..len].eq_ignore_ascii_case(RECYCLE_PATH) {
        return None;
    }
    let rest = path[len..].trim_start_matches(['\\', '/']);
    let mut parts = rest.splitn(3, ['\\', '/']);
    let letter = parts.next()?.chars().next()?.to_ascii_uppercase();
    let sid = parts.next()?;
    let suffix = parts.next()?;
    if !letter.is_ascii_alphabetic() || sid.is_empty() || suffix.is_empty() {
        return None;
    }
    Some((letter, sid.to_string(), suffix.to_string()))
}

fn data_file(drive: char, sid: &str, suffix: &str) -> PathBuf {
    PathBuf::from(format!("{drive}:\\$Recycle.Bin\\{sid}\\$R{suffix}"))
}

fn info_file(drive: char, sid: &str, suffix: &str) -> PathBuf {
    PathBuf::from(format!("{drive}:\\$Recycle.Bin\\{sid}\\$I{suffix}"))
}

fn info_suffix(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    if !lower.starts_with("$i") || name.len() <= 2 {
        return None;
    }
    Some(name[2..].to_string())
}

fn parse_record(bytes: &[u8]) -> Option<Record> {
    if bytes.len() < 28 {
        return None;
    }
    let qword = |at: usize| -> i64 {
        i64::from_le_bytes([
            bytes[at],
            bytes[at + 1],
            bytes[at + 2],
            bytes[at + 3],
            bytes[at + 4],
            bytes[at + 5],
            bytes[at + 6],
            bytes[at + 7],
        ])
    };
    let first = qword(0);
    let (size, filetime, text_at, text_end) = if first == 2 {
        // Version 2 (Windows 8+): header 2, size, time, name length, path.
        let size = qword(8).max(0) as u64;
        let filetime = qword(16);
        let name_len =
            i32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]).max(0) as usize;
        let end = bytes.len().min(28 + name_len * 2);
        (size, filetime, 28, end)
    } else {
        // Version 1: size, time, then a fixed 260-character path.
        let end = bytes.len().min(16 + 520);
        (first.max(0) as u64, qword(8), 16, end)
    };
    if text_at >= text_end {
        return None;
    }
    let original = decode_utf16(&bytes[text_at..text_end]);
    if original.is_empty() {
        return None;
    }
    Some(Record {
        size,
        deleted_ms: filetime_to_ms(filetime),
        original,
    })
}

fn decode_utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .take_while(|unit| *unit != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// Windows FILETIME (100 ns ticks since 1601) to Unix milliseconds.
fn filetime_to_ms(filetime: i64) -> Option<u64> {
    if filetime <= 0 {
        return None;
    }
    let ms = filetime / 10_000 - 11_644_473_600_000;
    (ms >= 0).then_some(ms as u64)
}

/// First free path, adding `(2)`, `(3)`… before the extension on a clash.
fn available_path(path: &Path, is_dir: bool) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_else(|| "Restored".to_string());
    let extension = if is_dir {
        None
    } else {
        path.extension()
            .map(|ext| ext.to_string_lossy().to_string())
    };
    for counter in 2..10_000u32 {
        let name = match &extension {
            Some(ext) => format!("{stem} ({counter}).{ext}"),
            None => format!("{stem} ({counter})"),
        };
        let candidate = parent.join(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    path.to_path_buf()
}

fn clear_readonly(path: &Path) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if meta.is_dir() {
        if let Ok(entries) = std::fs::read_dir(path) {
            for entry in entries.flatten() {
                clear_readonly(&entry.path());
            }
        }
    }
    if meta.permissions().readonly() {
        let mut permissions = meta.permissions();
        permissions.set_readonly(false);
        let _ = std::fs::set_permissions(path, permissions);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v2_record(size: u64, filetime: i64, original: &str) -> Vec<u8> {
        let units: Vec<u16> = original.encode_utf16().chain(std::iter::once(0)).collect();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&2i64.to_le_bytes());
        bytes.extend_from_slice(&(size as i64).to_le_bytes());
        bytes.extend_from_slice(&filetime.to_le_bytes());
        bytes.extend_from_slice(&(units.len() as i32).to_le_bytes());
        for unit in units {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    fn v1_record(size: u64, filetime: i64, original: &str) -> Vec<u8> {
        let units: Vec<u16> = original.encode_utf16().chain(std::iter::once(0)).collect();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(size as i64).to_le_bytes());
        bytes.extend_from_slice(&filetime.to_le_bytes());
        for unit in units {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn version_two_records_keep_size_time_and_path() {
        let filetime = 116_444_736_000_000_000 + 5_000 * 10_000;
        let record = parse_record(&v2_record(4096, filetime, "C:\\Users\\Ada\\notes.txt")).unwrap();
        assert_eq!(record.size, 4096);
        assert_eq!(record.deleted_ms, Some(5_000));
        assert_eq!(record.original, "C:\\Users\\Ada\\notes.txt");
    }

    #[test]
    fn version_one_records_parse_the_old_layout() {
        let record =
            parse_record(&v1_record(11, 116_444_736_000_000_000, "D:\\old\\file.bin")).unwrap();
        assert_eq!(record.size, 11);
        assert_eq!(record.deleted_ms, Some(0));
        assert_eq!(record.original, "D:\\old\\file.bin");
    }

    #[test]
    fn damaged_records_are_ignored() {
        assert!(parse_record(&[0u8; 4]).is_none());
        assert!(parse_record(&v2_record(1, 1, "")).is_none());
    }

    #[test]
    fn entry_paths_round_trip() {
        let path = format!("{RECYCLE_PATH}\\C\\S-1-5-21-10\\AB12.txt");
        assert!(is_inside_recycle(&path));
        assert_eq!(
            parse_entry(&path),
            Some(('C', "S-1-5-21-10".to_string(), "AB12.txt".to_string()))
        );
        assert!(is_recycle_path(RECYCLE_PATH));
        assert!(is_recycle_path("recycle bin"));
        assert!(!is_recycle_path("C:\\Recycle Bin"));
        assert!(!is_inside_recycle("C:\\Windows"));
    }

    #[test]
    fn record_names_are_kept_whole() {
        let suffix = info_suffix("$IAB12.txt").unwrap();
        assert_eq!(suffix, "AB12.txt");
        assert!(info_suffix("desktop.ini").is_none());
    }

    #[test]
    fn restore_names_follow_clashes() {
        let dir = std::env::temp_dir().join(format!("dfe-restore-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("note.txt");
        assert_eq!(available_path(&target, false), target);
        std::fs::write(&target, b"x").unwrap();
        assert_eq!(available_path(&target, false), dir.join("note (2).txt"));
        assert_eq!(
            available_path(&dir.join("Folder"), true),
            dir.join("Folder")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
