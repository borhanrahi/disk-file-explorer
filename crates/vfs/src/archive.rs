//! Archive browsing, extraction, creation and editing for `.zip`, `.rar`,
//! `.7z`, `.tar`, `.tar.gz` / `.tgz`, `.tar.zst` and `.iso`.
//!
//! An archive is addressed as `<archive path><separator><inner path>`, so
//! `C:\backup.zip\docs\readme.txt` lists and opens like an ordinary file.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use dfe_core::{DirListing, EntryInfo, EntryKind};

use crate::{VfsError, VfsProvider};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArchiveKind {
    Zip,
    Rar,
    SevenZ,
    Tar,
    TarGz,
    TarZst,
    Iso,
}

fn archive_kind(path: &str) -> Option<ArchiveKind> {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".zip") {
        Some(ArchiveKind::Zip)
    } else if lower.ends_with(".rar") {
        Some(ArchiveKind::Rar)
    } else if lower.ends_with(".7z") {
        Some(ArchiveKind::SevenZ)
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        Some(ArchiveKind::TarGz)
    } else if lower.ends_with(".tar.zst") || lower.ends_with(".tzst") {
        Some(ArchiveKind::TarZst)
    } else if lower.ends_with(".tar") {
        Some(ArchiveKind::Tar)
    } else if lower.ends_with(".iso") {
        Some(ArchiveKind::Iso)
    } else {
        None
    }
}

/// True when `path` is an existing archive file on disk.
pub fn is_archive_file(path: &str) -> bool {
    archive_kind(path).is_some() && Path::new(path).is_file()
}

/// True when `path` points at an archive file or inside one.
pub fn is_archive_path(path: &str) -> bool {
    split_archive_path(path).is_some()
}

/// True when `path` points inside an archive (not only at the archive file).
pub fn is_inside_archive(path: &str) -> bool {
    split_archive_path(path).is_some_and(|(_, inner)| !inner.is_empty())
}

/// Split `C:\backup.zip\docs\a.txt` into the archive file and the inner path
/// (`docs/a.txt`). Returns `None` when no archive file is part of the path.
pub fn split_archive_path(path: &str) -> Option<(String, String)> {
    if is_archive_file(path) {
        return Some((path.to_string(), String::new()));
    }
    for (index, ch) in path.char_indices() {
        if ch == '\\' || ch == '/' {
            let candidate = &path[..index];
            if is_archive_file(candidate) {
                return Some((
                    candidate.to_string(),
                    normalize_inner(&path[index + ch.len_utf8()..]),
                ));
            }
        }
    }
    None
}

/// Join an archive file and an inner `/`-separated path into the display path.
pub fn join_archive_path(archive: &str, inner: &str) -> String {
    let archive = archive.trim_end_matches(['\\', '/']);
    if inner.is_empty() {
        return archive.to_string();
    }
    let separator = std::path::MAIN_SEPARATOR_STR;
    format!("{archive}{separator}{}", inner.replace('/', separator))
}

fn normalize_inner(path: &str) -> String {
    path.split(['\\', '/'])
        .filter(|part| !part.is_empty() && *part != ".")
        .collect::<Vec<_>>()
        .join("/")
}

/// A safe entry name: no empty segments, `.`, `..`, drive letters or colons.
fn normalize_entry_name(name: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in name.split(['\\', '/']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') {
            return None;
        }
        parts.push(part);
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

#[derive(Debug, Clone)]
struct ArchiveItem {
    name: String,
    is_dir: bool,
    size: u64,
    modified_ms: Option<u64>,
}

#[derive(Debug, Clone)]
struct IsoEntry {
    is_dir: bool,
    extent: u64,
    size: u64,
    modified_ms: Option<u64>,
}

/// Read every entry of an archive as `/`-separated inner paths.
fn read_items(archive: &Path, kind: ArchiveKind) -> Result<Vec<ArchiveItem>, String> {
    match kind {
        ArchiveKind::Zip => read_zip_items(archive),
        ArchiveKind::Rar => read_rar_items(archive),
        ArchiveKind::SevenZ => read_sevenz_items(archive),
        ArchiveKind::Tar | ArchiveKind::TarGz | ArchiveKind::TarZst => {
            read_tar_items(archive, kind)
        }
        ArchiveKind::Iso => {
            let mut file = File::open(archive).map_err(|error| error.to_string())?;
            let map = iso_entries(&mut file)?;
            let mut items: Vec<ArchiveItem> = map
                .into_iter()
                .map(|(name, entry)| ArchiveItem {
                    name,
                    is_dir: entry.is_dir,
                    size: if entry.is_dir { 0 } else { entry.size },
                    modified_ms: entry.modified_ms,
                })
                .collect();
            items.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(items)
        }
    }
}

fn zip_name(file: &zip::read::ZipFile<'_, File>) -> String {
    file.name().map(|name| name.to_string()).unwrap_or_default()
}

fn read_zip_items(path: &Path) -> Result<Vec<ArchiveItem>, String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|error| error.to_string())?;
    let mut items = Vec::new();
    for index in 0..archive.len() {
        let file = archive.by_index(index).map_err(|error| error.to_string())?;
        let raw_name = zip_name(&file);
        let Some(name) = normalize_entry_name(&raw_name) else {
            continue;
        };
        items.push(ArchiveItem {
            name,
            is_dir: file.is_dir(),
            size: if file.is_dir() { 0 } else { file.size() },
            modified_ms: None,
        });
    }
    Ok(items)
}

fn timestamp_ms(time: std::io::Result<SystemTime>) -> Option<u64> {
    time.ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as u64)
}

fn read_rar_items(path: &Path) -> Result<Vec<ArchiveItem>, String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    let archive = unrar_rs::RarArchive::open(file).map_err(|error| error.to_string())?;
    let mut items = Vec::new();
    for member in archive.entries() {
        let Some(name) = normalize_entry_name(&member.name) else {
            continue;
        };
        items.push(ArchiveItem {
            name,
            is_dir: member.is_directory,
            size: if member.is_directory {
                0
            } else {
                member.unpacked_size.unwrap_or(0)
            },
            modified_ms: member.mtime.and_then(|time| timestamp_ms(Ok(time))),
        });
    }
    Ok(items)
}

fn read_sevenz_items(path: &Path) -> Result<Vec<ArchiveItem>, String> {
    let archive = sevenz_rust2::ArchiveReader::open(path, sevenz_rust2::Password::empty())
        .map_err(|error| error.to_string())?;
    let mut items = Vec::new();
    for entry in &archive.archive().files {
        let Some(name) = normalize_entry_name(&entry.name) else {
            continue;
        };
        items.push(ArchiveItem {
            name,
            is_dir: entry.is_directory,
            size: if entry.is_directory { 0 } else { entry.size },
            modified_ms: None,
        });
    }
    Ok(items)
}

fn tar_stream(archive: &Path, kind: ArchiveKind) -> Result<Box<dyn Read>, String> {
    let file = File::open(archive).map_err(|error| error.to_string())?;
    match kind {
        ArchiveKind::Tar => Ok(Box::new(BufReader::new(file))),
        ArchiveKind::TarGz => Ok(Box::new(flate2::read::GzDecoder::new(BufReader::new(file)))),
        ArchiveKind::TarZst => {
            let decoder = zstd::stream::read::Decoder::new(BufReader::new(file))
                .map_err(|error| error.to_string())?;
            Ok(Box::new(decoder))
        }
        _ => Err("Not a tar archive".to_string()),
    }
}

fn read_tar_items(path: &Path, kind: ArchiveKind) -> Result<Vec<ArchiveItem>, String> {
    let reader = tar_stream(path, kind)?;
    let mut archive = tar::Archive::new(reader);
    let entries = archive.entries().map_err(|error| error.to_string())?;
    let mut items = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = entry.path().map_err(|error| error.to_string())?;
        let raw_name = path.to_string_lossy();
        let Some(name) = normalize_entry_name(&raw_name) else {
            continue;
        };
        let is_dir = entry.header().entry_type().is_dir();
        items.push(ArchiveItem {
            name,
            is_dir,
            size: if is_dir { 0 } else { entry.size() },
            modified_ms: entry.header().mtime().ok().map(|secs| secs * 1000),
        });
    }
    Ok(items)
}

// --- ISO 9660 ---------------------------------------------------------------

fn read_sector(file: &mut File, lba: u64) -> Result<[u8; 2048], String> {
    let mut sector = [0u8; 2048];
    file.seek(SeekFrom::Start(lba * 2048))
        .map_err(|error| error.to_string())?;
    file.read_exact(&mut sector)
        .map_err(|error| error.to_string())?;
    Ok(sector)
}

fn iso_record(record: &[u8], joliet: bool) -> Option<(String, bool, u64, u64)> {
    let length = *record.first()? as usize;
    if length < 34 || record.len() < length {
        return None;
    }
    let extent = u32::from_le_bytes(record[2..6].try_into().ok()?) as u64;
    let size = u32::from_le_bytes(record[10..14].try_into().ok()?) as u64;
    let is_dir = record[25] & 0x02 != 0;
    let name_len = record[32] as usize;
    if 33 + name_len > length {
        return None;
    }
    let raw = &record[33..33 + name_len];
    if raw == [0] || raw == [1] {
        return None;
    }
    let mut name = if joliet {
        let units: Vec<u16> = raw
            .chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(raw).into_owned()
    };
    if !joliet {
        if let Some(position) = name.rfind(';') {
            name.truncate(position);
        }
    }
    let name = name.trim_end_matches('.').to_string();
    if name.is_empty() {
        return None;
    }
    Some((name, is_dir, extent, size))
}

fn iso_dir_extent(record: &[u8]) -> Option<(u64, u64)> {
    let length = *record.first()? as usize;
    if length < 34 || record.len() < length {
        return None;
    }
    if record[25] & 0x02 == 0 {
        return None;
    }
    let extent = u32::from_le_bytes(record[2..6].try_into().ok()?) as u64;
    let size = u32::from_le_bytes(record[10..14].try_into().ok()?) as u64;
    Some((extent, size))
}

fn iso_entries(file: &mut File) -> Result<HashMap<String, IsoEntry>, String> {
    let file_len = file.metadata().map_err(|error| error.to_string())?.len();
    let mut primary: Option<(u64, u64)> = None;
    let mut joliet: Option<(u64, u64)> = None;
    for lba in 16..80u64 {
        if (lba + 1) * 2048 > file_len {
            break;
        }
        let sector = read_sector(file, lba)?;
        if &sector[1..6] != b"CD001" {
            break;
        }
        match sector[0] {
            1 if primary.is_none() => {
                primary = iso_dir_extent(&sector[156..190]);
            }
            2 if joliet.is_none() && is_joliet(&sector) => {
                joliet = iso_dir_extent(&sector[156..190]);
            }
            255 => break,
            _ => {}
        }
    }
    let (use_joliet, (root_extent, root_size)) = match joliet {
        Some(root) => (true, root),
        None => match primary {
            Some(root) => (false, root),
            None => return Err("This ISO image has no readable ISO 9660 volume".to_string()),
        },
    };
    let mut map = HashMap::new();
    walk_iso(
        file,
        root_extent,
        root_size,
        "",
        use_joliet,
        file_len,
        &mut map,
        0,
    )?;
    Ok(map)
}

fn is_joliet(sector: &[u8]) -> bool {
    matches!(&sector[88..91], b"%/@" | b"%/C" | b"%/E")
}

#[allow(clippy::too_many_arguments)]
fn walk_iso(
    file: &mut File,
    extent: u64,
    size: u64,
    base: &str,
    joliet: bool,
    file_len: u64,
    map: &mut HashMap<String, IsoEntry>,
    depth: usize,
) -> Result<(), String> {
    if depth > 32 || size == 0 {
        return Ok(());
    }
    let start = extent.saturating_mul(2048);
    if start >= file_len {
        return Ok(());
    }
    let end = start.saturating_add(size).min(file_len);
    let mut data = vec![0u8; (end - start) as usize];
    file.seek(SeekFrom::Start(start))
        .map_err(|error| error.to_string())?;
    file.read_exact(&mut data)
        .map_err(|error| error.to_string())?;

    let mut offset = 0usize;
    while offset + 34 <= data.len() {
        let length = data[offset] as usize;
        if length == 0 {
            let next = (offset / 2048 + 1) * 2048;
            if next <= offset {
                break;
            }
            offset = next;
            continue;
        }
        if offset + length > data.len() {
            break;
        }
        if let Some((name, is_dir, child_extent, child_size)) =
            iso_record(&data[offset..offset + length], joliet)
        {
            if let Some(clean) = normalize_entry_name(&name) {
                let path = if base.is_empty() {
                    clean
                } else {
                    format!("{base}/{clean}")
                };
                map.entry(path.clone()).or_insert(IsoEntry {
                    is_dir,
                    extent: child_extent,
                    size: child_size,
                    modified_ms: None,
                });
                if is_dir && child_extent != extent {
                    walk_iso(
                        file,
                        child_extent,
                        child_size,
                        &path,
                        joliet,
                        file_len,
                        map,
                        depth + 1,
                    )?;
                }
            }
        }
        offset += length;
    }
    Ok(())
}

// --- Reading single entries -------------------------------------------------

/// Read every byte of a file inside an archive.
pub fn read_entry(path: &str) -> Result<Vec<u8>, String> {
    let (archive, inner) = split_archive_path(path)
        .filter(|(_, inner)| !inner.is_empty())
        .ok_or_else(|| "This path is not inside an archive".to_string())?;
    let kind = archive_kind(&archive).ok_or_else(|| "Unsupported archive type".to_string())?;
    read_entry_in(&archive, &inner, kind)
}

fn read_entry_in(archive: &str, inner: &str, kind: ArchiveKind) -> Result<Vec<u8>, String> {
    match kind {
        ArchiveKind::Zip => {
            let file = File::open(archive).map_err(|error| error.to_string())?;
            let mut zip = zip::ZipArchive::new(file).map_err(|error| error.to_string())?;
            for index in 0..zip.len() {
                let mut entry = zip.by_index(index).map_err(|error| error.to_string())?;
                if normalize_entry_name(&zip_name(&entry)).as_deref() == Some(inner) {
                    let mut bytes = Vec::new();
                    entry
                        .read_to_end(&mut bytes)
                        .map_err(|error| error.to_string())?;
                    return Ok(bytes);
                }
            }
            Err(format!("{inner} was not found in the archive"))
        }
        ArchiveKind::Rar => {
            let file = File::open(archive).map_err(|error| error.to_string())?;
            let mut rar = unrar_rs::RarArchive::open(file).map_err(|error| error.to_string())?;
            let names: Vec<String> = rar.entries().map(|member| member.name).collect();
            let index = names
                .iter()
                .position(|name| normalize_entry_name(name).as_deref() == Some(inner))
                .ok_or_else(|| format!("{inner} was not found in the archive"))?;
            let mut bytes = Vec::new();
            rar.by_index(index)
                .map_err(|error| error.to_string())?
                .copy_to(&mut bytes)
                .map_err(|error| error.to_string())?;
            Ok(bytes)
        }
        ArchiveKind::SevenZ => {
            let mut reader =
                sevenz_rust2::ArchiveReader::open(archive, sevenz_rust2::Password::empty())
                    .map_err(|error| error.to_string())?;
            let original = reader
                .archive()
                .files
                .iter()
                .find(|entry| normalize_entry_name(&entry.name).as_deref() == Some(inner))
                .map(|entry| entry.name.clone())
                .ok_or_else(|| format!("{inner} was not found in the archive"))?;
            reader
                .read_file(&original)
                .map_err(|error| error.to_string())
        }
        ArchiveKind::Tar | ArchiveKind::TarGz | ArchiveKind::TarZst => {
            let reader = tar_stream(Path::new(archive), kind)?;
            let mut tar = tar::Archive::new(reader);
            for entry in tar.entries().map_err(|error| error.to_string())? {
                let mut entry = entry.map_err(|error| error.to_string())?;
                let entry_path = entry.path().map_err(|error| error.to_string())?;
                if normalize_entry_name(&entry_path.to_string_lossy()).as_deref() == Some(inner) {
                    let mut bytes = Vec::new();
                    entry
                        .read_to_end(&mut bytes)
                        .map_err(|error| error.to_string())?;
                    return Ok(bytes);
                }
            }
            Err(format!("{inner} was not found in the archive"))
        }
        ArchiveKind::Iso => {
            let mut file = File::open(archive).map_err(|error| error.to_string())?;
            let file_len = file.metadata().map_err(|error| error.to_string())?.len();
            let map = iso_entries(&mut file)?;
            let entry = map
                .get(inner)
                .ok_or_else(|| format!("{inner} was not found in the image"))?;
            if entry.is_dir {
                return Err(format!("{inner} is a folder"));
            }
            let start = entry.extent.saturating_mul(2048);
            if start >= file_len {
                return Err("The file is outside the image".to_string());
            }
            let size = entry.size.min(file_len - start) as usize;
            let mut bytes = vec![0u8; size];
            file.seek(SeekFrom::Start(start))
                .map_err(|error| error.to_string())?;
            file.read_exact(&mut bytes)
                .map_err(|error| error.to_string())?;
            Ok(bytes)
        }
    }
}

/// Write an entry from inside an archive to a temp file and return its path.
/// Paths outside archives come back unchanged.
pub fn materialize(path: &str) -> Result<PathBuf, String> {
    if !is_inside_archive(path) {
        return Ok(PathBuf::from(path));
    }
    let (archive, inner) = split_archive_path(path).ok_or_else(|| "Not an archive".to_string())?;
    let metadata = fs::metadata(&archive).map_err(|error| error.to_string())?;
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    use std::hash::{Hash, Hasher};
    archive.hash(&mut hash);
    inner.hash(&mut hash);
    metadata.len().hash(&mut hash);
    metadata
        .modified()
        .ok()
        .and_then(|time| timestamp_ms(Ok(time)))
        .hash(&mut hash);
    let key = hash.finish();
    let file_name = Path::new(&inner)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .filter(|name| !name.is_empty() && !name.contains([':', '*', '?', '"', '<', '>', '|']))
        .unwrap_or_else(|| "file".to_string());
    let dir = std::env::temp_dir()
        .join("rustex")
        .join("archive-open")
        .join(format!("{key:016x}"));
    let target = dir.join(file_name);
    if !target.is_file() {
        fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        let bytes = read_entry_in(
            &archive,
            &inner,
            archive_kind(&archive).ok_or("Unsupported archive type")?,
        )?;
        fs::write(&target, bytes).map_err(|error| error.to_string())?;
    }
    Ok(target)
}

// --- Extraction -------------------------------------------------------------

fn safe_join(dest: &Path, name: &str) -> Option<PathBuf> {
    let clean = normalize_entry_name(name)?;
    let mut path = dest.to_path_buf();
    for part in clean.split('/') {
        path.push(part);
    }
    Some(path)
}

fn write_extracted(target: &Path, bytes: impl Read) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut out = File::create(target).map_err(|error| error.to_string())?;
    std::io::copy(&mut { bytes }, &mut out).map_err(|error| error.to_string())?;
    out.flush().map_err(|error| error.to_string())?;
    Ok(())
}

/// Extract an archive into `dest`, keeping only safe relative paths.
/// Returns the number of files written.
pub fn extract_archive(archive: &str, dest: &Path) -> Result<usize, String> {
    let kind = archive_kind(archive).ok_or_else(|| "Unsupported archive type".to_string())?;
    fs::create_dir_all(dest).map_err(|error| error.to_string())?;
    let mut written = 0usize;
    match kind {
        ArchiveKind::Zip => {
            let file = File::open(archive).map_err(|error| error.to_string())?;
            let mut zip = zip::ZipArchive::new(file).map_err(|error| error.to_string())?;
            for index in 0..zip.len() {
                let mut entry = zip.by_index(index).map_err(|error| error.to_string())?;
                let raw_name = zip_name(&entry);
                let Some(target) = safe_join(dest, &raw_name) else {
                    continue;
                };
                if entry.is_dir() {
                    fs::create_dir_all(&target).map_err(|error| error.to_string())?;
                } else {
                    write_extracted(&target, &mut entry)?;
                    written += 1;
                }
            }
        }
        ArchiveKind::Tar | ArchiveKind::TarGz | ArchiveKind::TarZst => {
            let reader = tar_stream(Path::new(archive), kind)?;
            let mut tar = tar::Archive::new(reader);
            for entry in tar.entries().map_err(|error| error.to_string())? {
                let mut entry = entry.map_err(|error| error.to_string())?;
                let entry_type = entry.header().entry_type();
                if !entry_type.is_file() && !entry_type.is_dir() {
                    continue;
                }
                let path = entry.path().map_err(|error| error.to_string())?;
                let Some(target) = safe_join(dest, &path.to_string_lossy()) else {
                    continue;
                };
                if entry_type.is_dir() {
                    fs::create_dir_all(&target).map_err(|error| error.to_string())?;
                } else {
                    write_extracted(&target, &mut entry)?;
                    written += 1;
                }
            }
        }
        ArchiveKind::SevenZ => {
            let items = read_sevenz_items(Path::new(archive))?;
            sevenz_rust2::decompress_file(archive, dest).map_err(|error| error.to_string())?;
            written = items.iter().filter(|item| !item.is_dir).count();
        }
        ArchiveKind::Rar => {
            let file = File::open(archive).map_err(|error| error.to_string())?;
            let mut rar = unrar_rs::RarArchive::open(file).map_err(|error| error.to_string())?;
            let members: Vec<_> = rar.entries().collect();
            for (index, member) in members.iter().enumerate() {
                if member.is_symlink || member.is_hardlink || member.is_file_copy {
                    continue;
                }
                let Some(target) = safe_join(dest, &member.name) else {
                    continue;
                };
                if member.is_directory {
                    fs::create_dir_all(&target).map_err(|error| error.to_string())?;
                } else {
                    if let Some(parent) = target.parent() {
                        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                    }
                    rar.by_index(index)
                        .map_err(|error| error.to_string())?
                        .unpack_to(&target)
                        .map_err(|error| error.to_string())?;
                    written += 1;
                }
            }
        }
        ArchiveKind::Iso => {
            let mut file = File::open(archive).map_err(|error| error.to_string())?;
            let file_len = file.metadata().map_err(|error| error.to_string())?.len();
            let map = iso_entries(&mut file)?;
            let mut names: Vec<&String> = map.keys().collect();
            names.sort();
            for name in names {
                let entry = &map[name];
                let Some(target) = safe_join(dest, name) else {
                    continue;
                };
                if entry.is_dir {
                    fs::create_dir_all(&target).map_err(|error| error.to_string())?;
                } else {
                    let start = entry.extent.saturating_mul(2048);
                    if start >= file_len {
                        continue;
                    }
                    let size = entry.size.min(file_len - start);
                    let mut bytes = vec![0u8; size as usize];
                    file.seek(SeekFrom::Start(start))
                        .map_err(|error| error.to_string())?;
                    file.read_exact(&mut bytes)
                        .map_err(|error| error.to_string())?;
                    write_extracted(&target, Cursor::new(bytes))?;
                    written += 1;
                }
            }
        }
    }
    Ok(written)
}

// --- Writing archives -------------------------------------------------------

/// Formats the explorer can create and edit. RAR and ISO stay read-only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    SevenZ,
    Tar,
    TarGz,
    TarZst,
    /// RAR is written through an installed WinRAR (`Rar.exe`); it is never edited in place.
    Rar,
}

impl ArchiveFormat {
    pub fn extension(self) -> &'static str {
        match self {
            ArchiveFormat::Zip => "zip",
            ArchiveFormat::SevenZ => "7z",
            ArchiveFormat::Tar => "tar",
            ArchiveFormat::TarGz => "tar.gz",
            ArchiveFormat::TarZst => "tar.zst",
            ArchiveFormat::Rar => "rar",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ArchiveFormat::Zip => "ZIP",
            ArchiveFormat::SevenZ => "7z",
            ArchiveFormat::Tar => "tar",
            ArchiveFormat::TarGz => "tar.gz",
            ArchiveFormat::TarZst => "tar.zst",
            ArchiveFormat::Rar => "RAR",
        }
    }

    pub fn from_extension(extension: &str) -> Option<Self> {
        match extension
            .trim_start_matches('.')
            .to_ascii_lowercase()
            .as_str()
        {
            "zip" => Some(ArchiveFormat::Zip),
            "7z" => Some(ArchiveFormat::SevenZ),
            "tar" => Some(ArchiveFormat::Tar),
            "tar.gz" | "tgz" => Some(ArchiveFormat::TarGz),
            "tar.zst" | "tzst" => Some(ArchiveFormat::TarZst),
            "rar" => Some(ArchiveFormat::Rar),
            _ => None,
        }
    }
}

fn kind_format(kind: ArchiveKind) -> Option<ArchiveFormat> {
    match kind {
        ArchiveKind::Zip => Some(ArchiveFormat::Zip),
        ArchiveKind::SevenZ => Some(ArchiveFormat::SevenZ),
        ArchiveKind::Tar => Some(ArchiveFormat::Tar),
        ArchiveKind::TarGz => Some(ArchiveFormat::TarGz),
        ArchiveKind::TarZst => Some(ArchiveFormat::TarZst),
        ArchiveKind::Rar | ArchiveKind::Iso => None,
    }
}

struct SourceEntry {
    path: PathBuf,
    name: String,
    is_dir: bool,
}

fn collect_source(source: &Path, name: &str, out: &mut Vec<SourceEntry>) -> Result<(), String> {
    let clean =
        normalize_entry_name(name).ok_or_else(|| format!("Unsafe archive entry name: {name}"))?;
    let metadata =
        fs::metadata(source).map_err(|error| format!("{}: {error}", source.display()))?;
    let is_dir = metadata.is_dir();
    out.push(SourceEntry {
        path: source.to_path_buf(),
        name: clean.clone(),
        is_dir,
    });
    if is_dir {
        let mut children: Vec<PathBuf> = fs::read_dir(source)
            .map_err(|error| format!("{}: {error}", source.display()))?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .collect();
        children.sort();
        for child in children {
            let child_name = child
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| format!("Cannot name an entry under {}", source.display()))?;
            collect_source(&child, &format!("{clean}/{child_name}"), out)?;
        }
    }
    Ok(())
}

fn collect_sources(sources: &[PathBuf]) -> Result<Vec<SourceEntry>, String> {
    let mut out = Vec::new();
    for source in sources {
        let name = source
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| format!("Cannot name the archive entry for {}", source.display()))?;
        collect_source(source, name, &mut out)?;
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.dedup_by(|a, b| a.name == b.name);
    Ok(out)
}

fn collect_tree(root: &Path) -> Result<Vec<SourceEntry>, String> {
    let mut out = Vec::new();
    let mut children: Vec<PathBuf> = fs::read_dir(root)
        .map_err(|error| error.to_string())?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    children.sort();
    for child in children {
        let name = child
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| format!("Cannot name an entry under {}", root.display()))?;
        collect_source(&child, name, &mut out)?;
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

fn write_entries(
    target: &Path,
    entries: &[SourceEntry],
    format: ArchiveFormat,
) -> Result<usize, String> {
    let files = entries.iter().filter(|entry| !entry.is_dir).count();
    match format {
        ArchiveFormat::Zip => {
            let file = File::create(target).map_err(|error| error.to_string())?;
            let mut zip = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            for entry in entries {
                if entry.is_dir {
                    zip.add_directory(entry.name.as_str(), options)
                        .map_err(|error| error.to_string())?;
                } else {
                    zip.start_file(entry.name.as_str(), options)
                        .map_err(|error| error.to_string())?;
                    let mut input = File::open(&entry.path).map_err(|error| error.to_string())?;
                    std::io::copy(&mut input, &mut zip).map_err(|error| error.to_string())?;
                }
            }
            zip.finish().map_err(|error| error.to_string())?;
        }
        ArchiveFormat::SevenZ => {
            let mut writer =
                sevenz_rust2::ArchiveWriter::create(target).map_err(|error| error.to_string())?;
            for entry in entries {
                let archive_entry =
                    sevenz_rust2::ArchiveEntry::from_path(&entry.path, entry.name.clone());
                if entry.is_dir {
                    writer
                        .push_archive_entry::<File>(archive_entry, None)
                        .map_err(|error| error.to_string())?;
                } else {
                    let input = File::open(&entry.path).map_err(|error| error.to_string())?;
                    writer
                        .push_archive_entry(archive_entry, Some(input))
                        .map_err(|error| error.to_string())?;
                }
            }
            writer.finish().map_err(|error| error.to_string())?;
        }
        ArchiveFormat::Tar => {
            let file = File::create(target).map_err(|error| error.to_string())?;
            let mut writer = write_tar(file, entries)?;
            writer.flush().map_err(|error| error.to_string())?;
        }
        ArchiveFormat::TarGz => {
            let file = File::create(target).map_err(|error| error.to_string())?;
            let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
            let encoder = write_tar(encoder, entries)?;
            let mut file = encoder.finish().map_err(|error| error.to_string())?;
            file.flush().map_err(|error| error.to_string())?;
        }
        ArchiveFormat::TarZst => {
            let file = File::create(target).map_err(|error| error.to_string())?;
            let encoder =
                zstd::stream::write::Encoder::new(file, 3).map_err(|error| error.to_string())?;
            let encoder = write_tar(encoder, entries)?;
            let mut file = encoder.finish().map_err(|error| error.to_string())?;
            file.flush().map_err(|error| error.to_string())?;
        }
        ArchiveFormat::Rar => return Err("RAR is written separately".to_string()),
    }
    Ok(files)
}

/// WinRAR's command line tool, when the machine has it installed.
fn rar_program() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("DFE_RAR").map(PathBuf::from) {
        if path.is_file() {
            return Some(path);
        }
    }
    #[cfg(windows)]
    for base in [
        "C:\\Program Files\\WinRAR\\Rar.exe",
        "C:\\Program Files (x86)\\WinRAR\\Rar.exe",
    ] {
        let path = PathBuf::from(base);
        if path.is_file() {
            return Some(path);
        }
    }
    let on_path = if cfg!(windows) { "Rar.exe" } else { "rar" };
    let probe = crate::hidden_command(on_path)
        .arg("-?")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match probe {
        Ok(_) => Some(PathBuf::from(on_path)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(PathBuf::from(on_path)),
    }
}

/// True when a RAR writer is available on this machine.
pub fn can_create_rar() -> bool {
    rar_program().is_some()
}

fn write_rar(target: &Path, sources: &[PathBuf]) -> Result<(), String> {
    let rar = rar_program()
        .ok_or_else(|| "Creating RAR archives needs WinRAR (Rar.exe) installed".to_string())?;
    let parent = sources
        .first()
        .and_then(|source| source.parent())
        .ok_or_else(|| "Cannot find the folder of the files to archive".to_string())?;
    if sources.iter().any(|source| source.parent() != Some(parent)) {
        return Err("RAR creation needs all items in one folder".to_string());
    }
    let mut names = Vec::new();
    for source in sources {
        let Some(name) = source.file_name() else {
            return Err(format!("Cannot name {}", source.display()));
        };
        names.push(name.to_os_string());
    }
    let output = crate::hidden_command(&rar)
        .current_dir(parent)
        .arg("a")
        .arg("-r")
        .arg("-y")
        .arg("-idq")
        .arg(target)
        .args(&names)
        .output()
        .map_err(|error| format!("Could not start WinRAR: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let detail = if detail.is_empty() {
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    } else {
        detail
    };
    Err(if detail.is_empty() {
        format!("WinRAR exited with {}", output.status)
    } else {
        format!("WinRAR failed: {detail}")
    })
}

fn write_tar<W: Write>(writer: W, entries: &[SourceEntry]) -> Result<W, String> {
    let mut builder = tar::Builder::new(writer);
    for entry in entries {
        if entry.is_dir {
            builder
                .append_dir(entry.name.as_str(), &entry.path)
                .map_err(|error| error.to_string())?;
        } else {
            builder
                .append_path_with_name(&entry.path, entry.name.as_str())
                .map_err(|error| error.to_string())?;
        }
    }
    builder.into_inner().map_err(|error| error.to_string())
}

fn temp_sibling(dest: &Path, tag: &str) -> PathBuf {
    let name = dest
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "archive".to_string());
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    dest.with_file_name(format!(".{name}.{tag}-{}-{stamp}", std::process::id()))
}

/// Put `temp` at `dest`, keeping the old file until the new one is in place.
fn swap_into_place(temp: &Path, dest: &Path) -> Result<(), String> {
    if !dest.exists() {
        return fs::rename(temp, dest).map_err(|error| error.to_string());
    }
    let backup = temp_sibling(dest, "bak");
    fs::rename(dest, &backup).map_err(|error| error.to_string())?;
    match fs::rename(temp, dest) {
        Ok(()) => {
            let _ = fs::remove_file(&backup);
            Ok(())
        }
        Err(error) => {
            let _ = fs::rename(&backup, dest);
            Err(error.to_string())
        }
    }
}

/// Create an archive at `dest` from files and folders. Returns the file count.
/// The archive is written to a temporary file and swapped in, so a failed
/// write never leaves a half-written archive at `dest`.
pub fn create_archive(
    dest: &Path,
    sources: &[PathBuf],
    format: ArchiveFormat,
) -> Result<usize, String> {
    if sources.is_empty() {
        return Err("Choose files or folders to archive".to_string());
    }
    if let Some(parent) = dest
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let entries = collect_sources(sources)?;
    if entries.is_empty() {
        return Err("Nothing to archive".to_string());
    }
    let temp = if format == ArchiveFormat::Rar {
        let mut path = temp_sibling(dest, "tmp");
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "archive".to_string());
        path.set_file_name(format!("{name}.rar"));
        path
    } else {
        temp_sibling(dest, "tmp")
    };
    let _ = fs::remove_file(&temp);
    let written = if format == ArchiveFormat::Rar {
        write_rar(&temp, sources).map(|()| entries.iter().filter(|entry| !entry.is_dir).count())
    } else {
        write_entries(&temp, &entries, format)
    };
    match written {
        Ok(files) => match swap_into_place(&temp, dest) {
            Ok(()) => Ok(files),
            Err(error) => {
                let _ = fs::remove_file(&temp);
                Err(error)
            }
        },
        Err(error) => {
            let _ = fs::remove_file(&temp);
            Err(error)
        }
    }
}

/// One change to apply inside an existing archive.
#[derive(Debug, Clone)]
pub enum ArchiveChange {
    /// Copy a file or folder from disk into the archive at `inner`.
    Add { source: PathBuf, inner: String },
    /// Add an empty folder inside the archive.
    CreateFolder { inner: String },
    /// Write a file inside the archive, replacing it when it exists.
    Write { inner: String, bytes: Vec<u8> },
    /// Remove an entry (a folder removes everything below it).
    Delete { inner: String },
    /// Move an entry inside the archive.
    Rename { from: String, to: String },
}

/// Scratch folder for archive edits, unique per process and call.
fn edit_scratch() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("dfe-archive-edit-{}-{stamp}", std::process::id()))
}

fn copy_into(source: &Path, target: &Path) -> Result<(), String> {
    let metadata = fs::metadata(source).map_err(|error| error.to_string())?;
    if metadata.is_dir() {
        fs::create_dir_all(target).map_err(|error| error.to_string())?;
        for child in fs::read_dir(source).map_err(|error| error.to_string())? {
            let child = child.map_err(|error| error.to_string())?;
            copy_into(&child.path(), &target.join(child.file_name()))?;
        }
    } else {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        fs::copy(source, target).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Apply a list of changes to an archive, keeping its format. The work happens
/// in a scratch folder and a temporary archive that is swapped in only after
/// it is complete, so a failure leaves the original archive untouched.
/// Returns the number of files in the archive afterwards.
pub fn edit_archive(archive: &str, changes: &[ArchiveChange]) -> Result<usize, String> {
    let kind = archive_kind(archive).ok_or_else(|| "Unsupported archive type".to_string())?;
    let format = kind_format(kind).ok_or_else(|| {
        format!(
            "{} archives are read-only",
            Path::new(archive)
                .extension()
                .map(|ext| ext.to_string_lossy().to_uppercase())
                .unwrap_or_default()
        )
    })?;
    let scratch = edit_scratch();
    let _ = fs::remove_dir_all(&scratch);
    let result = (|| -> Result<usize, String> {
        extract_archive(archive, &scratch)?;
        for change in changes {
            match change {
                ArchiveChange::Add { source, inner } => {
                    let target = safe_join(&scratch, inner)
                        .ok_or_else(|| format!("Unsafe archive entry name: {inner}"))?;
                    copy_into(source, &target)?;
                }
                ArchiveChange::CreateFolder { inner } => {
                    let target = safe_join(&scratch, inner)
                        .ok_or_else(|| format!("Unsafe archive entry name: {inner}"))?;
                    fs::create_dir_all(&target).map_err(|error| error.to_string())?;
                }
                ArchiveChange::Write { inner, bytes } => {
                    let target = safe_join(&scratch, inner)
                        .ok_or_else(|| format!("Unsafe archive entry name: {inner}"))?;
                    if let Some(parent) = target.parent() {
                        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                    }
                    fs::write(&target, bytes).map_err(|error| error.to_string())?;
                }
                ArchiveChange::Delete { inner } => {
                    let target = safe_join(&scratch, inner)
                        .ok_or_else(|| format!("Unsafe archive entry name: {inner}"))?;
                    if target.is_dir() {
                        fs::remove_dir_all(&target).map_err(|error| error.to_string())?;
                    } else if target.is_file() {
                        fs::remove_file(&target).map_err(|error| error.to_string())?;
                    } else {
                        return Err(format!("{inner} is not in the archive"));
                    }
                }
                ArchiveChange::Rename { from, to } => {
                    let source = safe_join(&scratch, from)
                        .ok_or_else(|| format!("Unsafe archive entry name: {from}"))?;
                    let target = safe_join(&scratch, to)
                        .ok_or_else(|| format!("Unsafe archive entry name: {to}"))?;
                    if !source.exists() {
                        return Err(format!("{from} is not in the archive"));
                    }
                    if let Some(parent) = target.parent() {
                        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                    }
                    if target.exists() && !same_entry(&source, &target) {
                        return Err(format!("{to} already exists in the archive"));
                    }
                    if same_entry(&source, &target) {
                        // Case-only rename on a case-insensitive disk: hop through a temp name.
                        let hop = temp_sibling(&source, "rename");
                        fs::rename(&source, &hop).map_err(|error| error.to_string())?;
                        fs::rename(&hop, &target).map_err(|error| error.to_string())?;
                    } else {
                        fs::rename(&source, &target).map_err(|error| error.to_string())?;
                    }
                }
            }
        }
        let entries = collect_tree(&scratch)?;
        let temp = temp_sibling(Path::new(archive), "tmp");
        let _ = fs::remove_file(&temp);
        match write_entries(&temp, &entries, format) {
            Ok(files) => match swap_into_place(&temp, Path::new(archive)) {
                Ok(()) => Ok(files),
                Err(error) => {
                    let _ = fs::remove_file(&temp);
                    Err(error)
                }
            },
            Err(error) => {
                let _ = fs::remove_file(&temp);
                Err(error)
            }
        }
    })();
    let _ = fs::remove_dir_all(&scratch);
    result
}

fn same_entry(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

// --- VfsProvider ------------------------------------------------------------

/// Archives exposed as read-only folders.
#[derive(Debug, Default, Clone, Copy)]
pub struct ArchiveVfs;

/// Every entry in an archive as a flat list of `/`-separated inner paths, for
/// the archive preview viewer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveEntryInfo {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
}

/// Every entry in an archive file (or inside one), sorted by path, capped at
/// `limit` rows.
pub fn list_archive_entries(path: &str, limit: usize) -> Result<Vec<ArchiveEntryInfo>, String> {
    let (archive, prefix) =
        split_archive_path(path).ok_or_else(|| "Not an archive path".to_string())?;
    let kind = archive_kind(&archive).ok_or_else(|| "Unsupported archive type".to_string())?;
    let items = read_items(Path::new(&archive), kind)?;
    let prefix = if prefix.is_empty() {
        String::new()
    } else {
        format!("{prefix}/")
    };
    let prefix_lower = prefix.to_lowercase();
    let mut entries: Vec<ArchiveEntryInfo> = items
        .into_iter()
        .filter(|item| {
            if prefix.is_empty() {
                true
            } else {
                item.name.starts_with(&prefix)
                    || item.name.to_lowercase().starts_with(&prefix_lower)
            }
        })
        .map(|item| {
            let name = if prefix.is_empty() {
                item.name
            } else {
                item.name[prefix.len()..].to_string()
            };
            ArchiveEntryInfo {
                name,
                size: if item.is_dir { 0 } else { item.size },
                is_dir: item.is_dir,
            }
        })
        .filter(|entry| !entry.name.is_empty())
        .collect();
    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    entries.truncate(limit);
    Ok(entries)
}

pub fn list_archive(path: &str) -> Result<DirListing, VfsError> {
    let (archive, inner) = split_archive_path(path)
        .ok_or_else(|| VfsError::Unsupported("Not an archive path".into()))?;
    let kind = archive_kind(&archive)
        .ok_or_else(|| VfsError::Unsupported(format!("Unsupported archive: {archive}")))?;
    let items = read_items(Path::new(&archive), kind).map_err(VfsError::Unsupported)?;
    let prefix = if inner.is_empty() {
        String::new()
    } else {
        format!("{inner}/")
    };
    let mut children: HashMap<String, EntryInfo> = HashMap::new();
    let prefix_lower = prefix.to_lowercase();
    for item in &items {
        let rest = if item.name.starts_with(&prefix) {
            &item.name[prefix.len()..]
        } else if item.name.to_lowercase().starts_with(&prefix_lower) {
            &item.name[prefix.len()..]
        } else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        let (first, nested) = match rest.split_once('/') {
            Some((first, _)) => (first, true),
            None => (rest, false),
        };
        let child_inner = if prefix.is_empty() {
            first.to_string()
        } else {
            format!("{prefix}{first}")
        };
        let is_dir = nested || item.is_dir;
        let child_path = join_archive_path(&archive, &child_inner);
        let visible_name = rest.split('/').next().unwrap_or(rest).to_string();
        children
            .entry(child_inner.clone())
            .and_modify(|entry| {
                if is_dir {
                    entry.kind = EntryKind::Directory;
                    entry.size = 0;
                }
            })
            .or_insert_with(|| EntryInfo {
                name: visible_name,
                path: child_path,
                kind: if is_dir {
                    EntryKind::Directory
                } else {
                    EntryKind::File
                },
                size: if is_dir { 0 } else { item.size },
                modified_ms: item.modified_ms,
                created_ms: None,
                accessed_ms: None,
                extension: Path::new(first)
                    .extension()
                    .map(|ext| ext.to_string_lossy().to_lowercase())
                    .filter(|ext| !ext.is_empty()),
                hidden: false,
                readonly: true,
                symlink: false,
            });
    }
    let mut entries: Vec<EntryInfo> = children.into_values().collect();
    entries.sort_by(|a, b| {
        let a_dir = a.kind == EntryKind::Directory;
        let b_dir = b.kind == EntryKind::Directory;
        b_dir
            .cmp(&a_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    let parent = if inner.is_empty() {
        Path::new(&archive)
            .parent()
            .map(|parent| parent.to_string_lossy().to_string())
    } else {
        match inner.rsplit_once('/') {
            Some((parent_inner, _)) => Some(join_archive_path(&archive, parent_inner)),
            None => Some(archive.clone()),
        }
    };
    Ok(DirListing {
        path: join_archive_path(&archive, &inner),
        parent,
        entries,
        read_errors: 0,
    })
}

impl VfsProvider for ArchiveVfs {
    fn list(&self, path: &str) -> Result<DirListing, VfsError> {
        list_archive(path)
    }

    fn metadata(&self, path: &str) -> Result<EntryInfo, VfsError> {
        let listing = list_archive(path)?;
        let name = Path::new(&listing.path)
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| listing.path.clone());
        Ok(EntryInfo {
            name,
            path: listing.path,
            kind: EntryKind::Directory,
            size: 0,
            modified_ms: None,
            created_ms: None,
            accessed_ms: None,
            extension: None,
            hidden: false,
            readonly: true,
            symlink: false,
        })
    }

    fn open(&self, path: &str) -> Result<Box<dyn Read + Send>, VfsError> {
        read_entry(path)
            .map(|bytes| Box::new(Cursor::new(bytes)) as Box<dyn Read + Send>)
            .map_err(VfsError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dfe-archive-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_zip(path: &Path) {
        let file = File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("docs/hello.txt", options).unwrap();
        zip.write_all(b"hello zip").unwrap();
        zip.start_file("root.txt", options).unwrap();
        zip.write_all(b"root").unwrap();
        zip.finish().unwrap();
    }

    fn make_tar(path: &Path) {
        let file = File::create(path).unwrap();
        let mut builder = tar::Builder::new(file);
        let mut header = tar::Header::new_gnu();
        header.set_size(9);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, "inner/note.txt", &b"hello tar"[..])
            .unwrap();
        builder.finish().unwrap();
    }

    fn make_iso(path: &Path) {
        let mut image = vec![0u8; 24 * 2048];
        // Primary volume descriptor at sector 16.
        let pvd = 16 * 2048;
        image[pvd] = 1;
        image[pvd + 1..pvd + 6].copy_from_slice(b"CD001");
        image[pvd + 6] = 1;
        let root = pvd + 156;
        image[root] = 34;
        image[root + 2..root + 6].copy_from_slice(&20u32.to_le_bytes());
        image[root + 10..root + 14].copy_from_slice(&2048u32.to_le_bytes());
        image[root + 25] = 0x02;
        image[root + 32] = 1;
        // Terminator at sector 17.
        image[17 * 2048] = 255;
        image[17 * 2048 + 1..17 * 2048 + 6].copy_from_slice(b"CD001");
        // Root directory at sector 20: ".", ".." and HELLO.TXT;1.
        let mut offset = 20 * 2048;
        for name in [[0u8].as_slice(), [1u8].as_slice()] {
            image[offset] = 34;
            image[offset + 2..offset + 6].copy_from_slice(&20u32.to_le_bytes());
            image[offset + 10..offset + 14].copy_from_slice(&2048u32.to_le_bytes());
            image[offset + 25] = 0x02;
            image[offset + 32] = 1;
            image[offset + 33] = name[0];
            offset += 34;
        }
        let name = b"HELLO.TXT;1";
        let length = 33 + name.len() + (name.len() % 2);
        image[offset] = length as u8;
        image[offset + 2..offset + 6].copy_from_slice(&21u32.to_le_bytes());
        image[offset + 10..offset + 14].copy_from_slice(&5u32.to_le_bytes());
        image[offset + 32] = name.len() as u8;
        image[offset + 33..offset + 33 + name.len()].copy_from_slice(name);
        image[21 * 2048..21 * 2048 + 5].copy_from_slice(b"hello");
        fs::write(path, image).unwrap();
    }

    #[test]
    fn zips_list_like_folders_and_extract() {
        let dir = temp_dir("zip");
        let archive = dir.join("sample.zip");
        make_zip(&archive);
        let root = list_archive(archive.to_str().unwrap()).unwrap();
        let names: Vec<&str> = root.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["docs", "root.txt"]);
        assert_eq!(root.parent, Some(dir.to_string_lossy().to_string()));
        let docs_path = join_archive_path(archive.to_str().unwrap(), "docs");
        let docs = list_archive(&docs_path).unwrap();
        assert_eq!(docs.entries[0].name, "hello.txt");
        let inner = join_archive_path(archive.to_str().unwrap(), "docs/hello.txt");
        assert_eq!(read_entry(&inner).unwrap(), b"hello zip");
        assert_eq!(docs.parent, Some(archive.to_string_lossy().to_string()));
        let dest = dir.join("out");
        assert_eq!(
            extract_archive(archive.to_str().unwrap(), &dest).unwrap(),
            2
        );
        assert_eq!(
            fs::read(dest.join("docs").join("hello.txt")).unwrap(),
            b"hello zip"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tars_list_and_extract() {
        let dir = temp_dir("tar");
        let archive = dir.join("sample.tar");
        make_tar(&archive);
        let root = list_archive(archive.to_str().unwrap()).unwrap();
        assert_eq!(root.entries[0].name, "inner");
        let inner = join_archive_path(archive.to_str().unwrap(), "inner/note.txt");
        assert_eq!(read_entry(&inner).unwrap(), b"hello tar");
        let dest = dir.join("out");
        assert_eq!(
            extract_archive(archive.to_str().unwrap(), &dest).unwrap(),
            1
        );
        assert_eq!(
            fs::read(dest.join("inner").join("note.txt")).unwrap(),
            b"hello tar"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn iso_images_list_and_extract() {
        let dir = temp_dir("iso");
        let archive = dir.join("sample.iso");
        make_iso(&archive);
        let root = list_archive(archive.to_str().unwrap()).unwrap();
        assert_eq!(root.entries[0].name, "HELLO.TXT");
        let inner = join_archive_path(archive.to_str().unwrap(), "HELLO.TXT");
        assert_eq!(read_entry(&inner).unwrap(), b"hello");
        let dest = dir.join("out");
        assert_eq!(
            extract_archive(archive.to_str().unwrap(), &dest).unwrap(),
            1
        );
        assert_eq!(fs::read(dest.join("HELLO.TXT")).unwrap(), b"hello");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sevenz_lists_reads_and_extracts() {
        let dir = temp_dir("7z");
        let src = dir.join("src");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("sub").join("a.txt"), b"hello 7z").unwrap();
        let archive = dir.join("sample.7z");
        sevenz_rust2::compress_to_path(&src, &archive).unwrap();
        let root = list_archive(archive.to_str().unwrap()).unwrap();
        assert!(root.entries.iter().any(|entry| entry.name == "sub"));
        let inner = join_archive_path(archive.to_str().unwrap(), "sub/a.txt");
        assert_eq!(read_entry(&inner).unwrap(), b"hello 7z");
        let dest = dir.join("out");
        assert_eq!(
            extract_archive(archive.to_str().unwrap(), &dest).unwrap(),
            1
        );
        assert_eq!(
            fs::read(dest.join("sub").join("a.txt")).unwrap(),
            b"hello 7z"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tar_gz_lists_and_extracts() {
        let dir = temp_dir("tgz");
        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);
            let mut header = tar::Header::new_gnu();
            header.set_size(8);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, "gz/data.txt", &b"hello gz"[..])
                .unwrap();
            builder.finish().unwrap();
        }
        let archive = dir.join("sample.tar.gz");
        let file = File::create(&archive).unwrap();
        let mut encoder = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
        encoder.write_all(&tar_bytes).unwrap();
        encoder.finish().unwrap();
        let inner = join_archive_path(archive.to_str().unwrap(), "gz/data.txt");
        assert_eq!(read_entry(&inner).unwrap(), b"hello gz");
        let dest = dir.join("out");
        assert_eq!(
            extract_archive(archive.to_str().unwrap(), &dest).unwrap(),
            1
        );
        assert_eq!(
            fs::read(dest.join("gz").join("data.txt")).unwrap(),
            b"hello gz"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn creates_zip_7z_and_tar_zst() {
        for format in [
            ArchiveFormat::Zip,
            ArchiveFormat::SevenZ,
            ArchiveFormat::Tar,
            ArchiveFormat::TarGz,
            ArchiveFormat::TarZst,
        ] {
            let dir = temp_dir(&format!("create-{}", format.extension().replace('.', "-")));
            let source = dir.join("project");
            fs::create_dir_all(source.join("docs")).unwrap();
            fs::write(source.join("docs").join("readme.txt"), b"new archive").unwrap();
            fs::write(source.join("root.txt"), b"root file").unwrap();
            let dest = dir.join(format!("bundle.{}", format.extension()));
            let files = create_archive(&dest, &[source.clone()], format).unwrap();
            assert_eq!(files, 2, "{}", format.label());

            let root = list_archive(dest.to_str().unwrap()).unwrap();
            let names: Vec<&str> = root
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect();
            assert_eq!(names, vec!["project"], "{}", format.label());
            let inner = join_archive_path(dest.to_str().unwrap(), "project/docs/readme.txt");
            assert_eq!(read_entry(&inner).unwrap(), b"new archive");

            let out = dir.join("out");
            assert_eq!(extract_archive(dest.to_str().unwrap(), &out).unwrap(), 2);
            assert_eq!(
                fs::read(out.join("project").join("docs").join("readme.txt")).unwrap(),
                b"new archive"
            );
            // No temp or backup files survive next to the archive.
            let leftovers: Vec<String> = fs::read_dir(&dir)
                .unwrap()
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().to_string())
                .filter(|name| name.starts_with('.'))
                .collect();
            assert!(leftovers.is_empty(), "{leftovers:?}");
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn creates_rar_when_winrar_is_installed() {
        if !can_create_rar() {
            return;
        }
        let dir = temp_dir("create-rar");
        let source = dir.join("project");
        fs::create_dir_all(source.join("docs")).unwrap();
        fs::write(source.join("docs").join("readme.txt"), b"new rar").unwrap();
        fs::write(source.join("root.txt"), b"root").unwrap();
        let dest = dir.join("bundle.rar");
        assert_eq!(
            create_archive(&dest, &[source], ArchiveFormat::Rar).unwrap(),
            2
        );
        let root = list_archive(dest.to_str().unwrap()).unwrap();
        assert_eq!(root.entries[0].name, "project");
        let inner = join_archive_path(dest.to_str().unwrap(), "project/docs/readme.txt");
        assert_eq!(read_entry(&inner).unwrap(), b"new rar");
        let out = dir.join("out");
        assert_eq!(extract_archive(dest.to_str().unwrap(), &out).unwrap(), 2);
        assert_eq!(
            fs::read(out.join("project").join("docs").join("readme.txt")).unwrap(),
            b"new rar"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn edits_archives_in_place() {
        for format in [
            ArchiveFormat::Zip,
            ArchiveFormat::SevenZ,
            ArchiveFormat::Tar,
            ArchiveFormat::TarGz,
            ArchiveFormat::TarZst,
        ] {
            let label = format.label().to_string();
            let dir = temp_dir(&format!("edit-{}", format.extension().replace('.', "-")));
            let source = dir.join("seed");
            fs::create_dir_all(source.join("dir")).unwrap();
            fs::write(source.join("a.txt"), b"alpha").unwrap();
            fs::write(source.join("dir").join("b.txt"), b"beta").unwrap();
            let archive = dir.join(format!("work.{}", format.extension()));
            create_archive(&archive, &[source.clone()], format).unwrap();
            let archive_str = archive.to_str().unwrap().to_string();

            let extra = dir.join("extra.txt");
            fs::write(&extra, b"added").unwrap();
            edit_archive(
                &archive_str,
                &[
                    ArchiveChange::Add {
                        source: extra,
                        inner: "seed/dir/extra.txt".to_string(),
                    },
                    ArchiveChange::Rename {
                        from: "seed/a.txt".to_string(),
                        to: "seed/renamed.txt".to_string(),
                    },
                ],
            )
            .unwrap();
            let renamed = join_archive_path(&archive_str, "seed/renamed.txt");
            assert_eq!(read_entry(&renamed).unwrap(), b"alpha", "{label}");
            let added = join_archive_path(&archive_str, "seed/dir/extra.txt");
            assert_eq!(read_entry(&added).unwrap(), b"added", "{label}");

            edit_archive(
                &archive_str,
                &[ArchiveChange::Delete {
                    inner: "seed/dir".to_string(),
                }],
            )
            .unwrap();
            let listing = list_archive(&join_archive_path(&archive_str, "seed")).unwrap();
            let names: Vec<&str> = listing
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect();
            assert_eq!(names, vec!["renamed.txt"], "{label}");

            edit_archive(
                &archive_str,
                &[
                    ArchiveChange::CreateFolder {
                        inner: "seed/empty".to_string(),
                    },
                    ArchiveChange::Write {
                        inner: "seed/notes.txt".to_string(),
                        bytes: b"note".to_vec(),
                    },
                ],
            )
            .unwrap();
            let written = join_archive_path(&archive_str, "seed/notes.txt");
            assert_eq!(read_entry(&written).unwrap(), b"note", "{label}");
            let empty = list_archive(&join_archive_path(&archive_str, "seed/empty")).unwrap();
            assert!(empty.entries.is_empty(), "{label}");

            // Traversal and missing entries fail without touching the archive.
            let before = fs::read(&archive).unwrap();
            assert!(
                edit_archive(
                    &archive_str,
                    &[ArchiveChange::Add {
                        source: dir.join("extra.txt"),
                        inner: "../escape.txt".to_string(),
                    }],
                )
                .is_err()
            );
            assert!(
                edit_archive(
                    &archive_str,
                    &[ArchiveChange::Delete {
                        inner: "seed/missing.txt".to_string(),
                    }],
                )
                .is_err()
            );
            assert_eq!(fs::read(&archive).unwrap(), before, "{label}");
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn read_only_archives_reject_edits() {
        let dir = temp_dir("readonly");
        let iso = dir.join("image.iso");
        make_iso(&iso);
        let error = edit_archive(
            iso.to_str().unwrap(),
            &[ArchiveChange::Delete {
                inner: "HELLO.TXT".to_string(),
            }],
        )
        .unwrap_err();
        assert!(error.contains("read-only"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_create_leaves_no_archive() {
        let dir = temp_dir("failed-create");
        let missing = dir.join("missing.txt");
        let dest = dir.join("out.zip");
        assert!(create_archive(&dest, &[missing], ArchiveFormat::Zip).is_err());
        assert!(!dest.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn archive_paths_split_and_reject_traversal() {
        assert_eq!(normalize_entry_name("../evil.txt"), None);
        assert_eq!(normalize_entry_name("C:/evil.txt"), None);
        assert_eq!(
            normalize_entry_name("docs\\sub/readme.txt").as_deref(),
            Some("docs/sub/readme.txt")
        );
        assert!(split_archive_path("C:\\not-an-archive\\file.txt").is_none());
    }
}
