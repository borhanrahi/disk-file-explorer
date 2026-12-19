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
    #[cfg(windows)]
    let (mut entries, read_errors) =
        list_entries_win32(&abs).map_err(|e| VfsError::io(&abs, e))?;
    #[cfg(not(windows))]
    let (mut entries, read_errors) = {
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
        (entries, read_errors)
    };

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

/// One `FindFirstFileExW` pass: names, attributes, sizes and times come back
/// together, so a folder costs one system call per entry instead of a stat.
#[cfg(windows)]
fn list_entries_win32(dir: &Path) -> std::io::Result<(Vec<EntryInfo>, u32)> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, GetLastError,
    };
    use windows::Win32::Storage::FileSystem::{
        FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
        FIND_FIRST_EX_LARGE_FETCH, WIN32_FIND_DATAW,
    };
    use windows::core::PCWSTR;

    let mut pattern: Vec<u16> = dir.as_os_str().encode_wide().collect();
    if !pattern
        .last()
        .is_some_and(|last| *last == u16::from(b'\\') || *last == u16::from(b'/'))
    {
        pattern.push(u16::from(b'\\'));
    }
    pattern.extend_from_slice(&[u16::from(b'*'), 0]);

    let mut data = WIN32_FIND_DATAW::default();
    let handle = match unsafe {
        FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            &mut data as *mut _ as *mut _,
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    } {
        Ok(handle) => handle,
        Err(_) => {
            let code = unsafe { GetLastError() };
            // An empty folder reports "file not found"; anything else is real.
            if code == ERROR_FILE_NOT_FOUND {
                return Ok((Vec::new(), 0));
            }
            return Err(std::io::Error::from_raw_os_error(code.0 as i32));
        }
    };

    let mut entries = Vec::new();
    let mut read_errors = 0u32;
    loop {
        match entry_from_find_data(dir, &data) {
            Ok(Some(info)) => entries.push(info),
            Ok(None) => {}
            Err(_) => read_errors += 1,
        }
        if unsafe { FindNextFileW(handle, &mut data) }.is_err() {
            if unsafe { GetLastError() } != ERROR_NO_MORE_FILES {
                read_errors += 1;
            }
            break;
        }
    }
    let _ = unsafe { FindClose(handle) };
    Ok((entries, read_errors))
}

#[cfg(windows)]
fn entry_from_find_data(
    dir: &Path,
    data: &windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW,
) -> std::io::Result<Option<EntryInfo>> {
    let name_len = data
        .cFileName
        .iter()
        .position(|character| *character == 0)
        .unwrap_or(data.cFileName.len());
    if name_len == 0 {
        return Ok(None);
    }
    let name = String::from_utf16_lossy(&data.cFileName[..name_len]);
    if name == "." || name == ".." {
        return Ok(None);
    }
    let path = dir.join(&name);
    // Links and junctions keep the careful path so they browse like folders.
    if data.dwFileAttributes & windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
    {
        return entry_info(&path).map(Some);
    }
    let is_dir = data.dwFileAttributes
        & windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY.0
        != 0;
    let size = ((data.nFileSizeHigh as u64) << 32) | data.nFileSizeLow as u64;
    let extension = path
        .extension()
        .map(|extension| extension.to_string_lossy().to_lowercase())
        .filter(|extension| !extension.is_empty());
    Ok(Some(EntryInfo {
        name,
        path: path_to_string(&path),
        kind: if is_dir {
            EntryKind::Directory
        } else {
            EntryKind::File
        },
        size: if is_dir { 0 } else { size },
        modified_ms: filetime_ms(data.ftLastWriteTime),
        created_ms: filetime_ms(data.ftCreationTime),
        extension,
        hidden: data.dwFileAttributes
            & windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN.0
            != 0,
        readonly: data.dwFileAttributes
            & windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_READONLY.0
            != 0,
        symlink: false,
    }))
}

/// FILETIME (100 ns since 1601) to Unix milliseconds.
#[cfg(windows)]
fn filetime_ms(time: windows::Win32::Foundation::FILETIME) -> Option<u64> {
    const EPOCH_DIFF_MS: u64 = 11_644_473_600_000;
    let ticks = ((time.dwHighDateTime as u64) << 32) | time.dwLowDateTime as u64;
    if ticks == 0 {
        return None;
    }
    Some((ticks / 10_000).saturating_sub(EPOCH_DIFF_MS))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dfe-local-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_local_listing_reads_names_kinds_and_sizes() {
        let dir = scratch("listing");
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("note.txt"), b"hello").unwrap();
        let listing = LocalVfs.list(&dir.to_string_lossy()).unwrap();
        assert_eq!(listing.entries.len(), 2);
        let folder = listing
            .entries
            .iter()
            .find(|entry| entry.name == "sub")
            .unwrap();
        assert_eq!(folder.kind, EntryKind::Directory);
        assert_eq!(folder.size, 0);
        let file = listing
            .entries
            .iter()
            .find(|entry| entry.name == "note.txt")
            .unwrap();
        assert_eq!(file.kind, EntryKind::File);
        assert_eq!(file.size, 5);
        assert_eq!(file.extension.as_deref(), Some("txt"));
        assert!(file.modified_ms.is_some());
        assert_eq!(listing.read_errors, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_folder_lists_nothing() {
        let dir = scratch("empty");
        let listing = LocalVfs.list(&dir.to_string_lossy()).unwrap();
        assert!(listing.entries.is_empty());
        assert_eq!(listing.read_errors, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_folder_is_an_error() {
        let dir = scratch("missing").join("nope");
        assert!(LocalVfs.list(&dir.to_string_lossy()).is_err());
    }
}
