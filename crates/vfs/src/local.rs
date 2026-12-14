use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use dfe_core::{DirListing, EntryInfo, EntryKind};

use crate::{VfsError, VfsProvider};

/// The physical filesystem, addressed with ordinary OS paths.
#[derive(Debug, Default, Clone, Copy)]
pub struct LocalVfs;

impl VfsProvider for LocalVfs {
    fn list(&self, path: &str) -> Result<DirListing, VfsError> {
        list_local(path)
    }

    fn metadata(&self, path: &str) -> Result<EntryInfo, VfsError> {
        let abs = normalize_path(path);
        entry_info(&abs).map_err(|e| VfsError::io(&abs, e))
    }

    fn open(&self, path: &str) -> Result<Box<dyn Read + Send>, VfsError> {
        let abs = normalize_path(path);
        let file = fs::File::open(&abs).map_err(|e| VfsError::io(&abs, e))?;
        Ok(Box::new(file))
    }
}

fn list_local(path: &str) -> Result<DirListing, VfsError> {
    let abs = normalize_path(path);
    let read = fs::read_dir(&abs).map_err(|e| VfsError::io(&abs, e))?;

    let mut entries = Vec::new();
    let mut read_errors = 0u32;

    for item in read {
        match item {
            Ok(dir_entry) => match entry_info(&dir_entry.path()) {
                Ok(info) => entries.push(info),
                Err(_) => read_errors += 1,
            },
            Err(_) => read_errors += 1,
        }
    }

    // Folders first, then case-insensitive name order.
    entries.sort_by(|a, b| {
        let a_dir = a.kind == EntryKind::Directory;
        let b_dir = b.kind == EntryKind::Directory;
        b_dir
            .cmp(&a_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    let parent = abs.parent().map(path_to_string);

    Ok(DirListing {
        path: path_to_string(&abs),
        parent,
        entries,
        read_errors,
    })
}

fn entry_info(path: &Path) -> std::io::Result<EntryInfo> {
    let link_md = fs::symlink_metadata(path)?;
    let symlink = link_md.file_type().is_symlink();

    // Follow links when we can so a symlinked folder still browses like one.
    let md = if symlink {
        fs::metadata(path).unwrap_or_else(|_| link_md.clone())
    } else {
        link_md.clone()
    };

    let kind = if md.is_dir() {
        EntryKind::Directory
    } else {
        EntryKind::File
    };

    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string());

    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .filter(|e| !e.is_empty());

    Ok(EntryInfo {
        name,
        path: path_to_string(path),
        kind,
        size: if kind == EntryKind::Directory { 0 } else { md.len() },
        modified_ms: timestamp_ms(md.modified()),
        created_ms: timestamp_ms(md.created()),
        extension,
        hidden: is_hidden(path, &link_md),
        readonly: md.permissions().readonly(),
        symlink,
    })
}

/// Resolve user input to an absolute path without following links or adding a
/// `\\?\` prefix that would leak into the UI.
pub fn normalize_path(input: &str) -> PathBuf {
    let trimmed = input.trim();
    let path = Path::new(trimmed);
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

fn path_to_string(path: &Path) -> String {
    let raw = path.to_string_lossy().to_string();
    raw.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(raw)
}

fn timestamp_ms(time: std::io::Result<SystemTime>) -> Option<u64> {
    time.ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
}

#[cfg(windows)]
fn is_hidden(_path: &Path, md: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    md.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0
}

#[cfg(not(windows))]
fn is_hidden(path: &Path, _md: &fs::Metadata) -> bool {
    path.file_name()
        .map(|n| n.to_string_lossy().starts_with('.'))
        .unwrap_or(false)
}
