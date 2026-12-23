//! NTFS `$MFT` fast scan.
//!
//! Reads the Master File Table straight from the volume so every file shows up,
//! hidden and system ones included, without walking directories. Reading a raw
//! volume needs an elevated process; every failure returns `None` and the caller
//! falls back to the recursive walk.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Duration, Instant};

use rayon::prelude::*;

use crate::scan::{FileStat, JournalMark, ScanNode, ScanProgress, ScanResult};

const MFT_RECORD_SIZE: usize = 1024;
const MAX_DEPTH: usize = 256;
const MAX_CHILDREN: usize = 128;
const MAX_LARGEST_FILES: usize = 64;

/// The record holding `$Bitmap`, NTFS's one-bit-per-cluster in-use map.
const BITMAP_RECORD: usize = 6;

#[derive(Clone, Copy, Debug)]
struct BootInfo {
    bytes_per_sector: u32,
    sectors_per_cluster: u32,
    mft_lcn: u64,
}

impl BootInfo {
    fn cluster_size(self) -> u64 {
        u64::from(self.bytes_per_sector) * u64::from(self.sectors_per_cluster)
    }

    fn mft_offset(self) -> u64 {
        self.mft_lcn * self.cluster_size()
    }
}

#[derive(Clone, Debug)]
struct Record {
    parent: u64,
    name: String,
    size: u64,
    /// Bytes really occupied on disk, from the runlists.
    allocated: u64,
    modified: u64,
    is_dir: bool,
    /// Named `$DATA` streams beyond the main one (alternate data streams).
    streams: u32,
    /// The file is marked sparse or compressed.
    sparse: bool,
    compressed: bool,
    /// Non-zero when this record is an `$ATTRIBUTE_LIST` extension of that
    /// base record: it is not a file of its own.
    base: u64,
}

/// Scan a drive root from the MFT. Returns `None` for non-roots, non-NTFS
/// volumes, or when the process lacks the rights to read the volume.
pub fn scan_mft(path: &str, progress: Option<std::sync::Arc<ScanProgress>>) -> Option<ScanResult> {
    let drive = drive_root(path)?;
    let started = Instant::now();
    let mut volume = File::open(format!("\\\\.\\{drive}")).ok()?;
    let journal = query_journal(&volume);

    let mut boot = [0u8; 512];
    volume.read_exact(&mut boot).ok()?;
    let info = parse_boot_sector(&boot)?;

    volume.seek(SeekFrom::Start(info.mft_offset())).ok()?;
    let mut first = vec![0u8; MFT_RECORD_SIZE];
    volume.read_exact(&mut first).ok()?;
    if !apply_fixups(&mut first, info.bytes_per_sector as usize) {
        return None;
    }
    let (data_size, extents) = data_attribute(&first)?;
    let (mut records, bitmap) = parse_extents(
        &mut volume,
        info.cluster_size(),
        &extents,
        data_size,
        info.bytes_per_sector as usize,
        progress,
    )?;
    merge_extensions(&mut records);

    let mut result = build_result(&records, started.elapsed(), &drive)?;
    if let Some((bitmap_size, bitmap_extents)) = bitmap {
        result.volume_used = read_bitmap_used(
            &mut volume,
            info.cluster_size(),
            &bitmap_extents,
            bitmap_size,
        );
    }
    result.journal = journal;
    Some(result)
}

/// Scan any folder from the drive's `$MFT` when the volume is readable: the
/// table is read once for the drive and the folder is taken as a subtree.
/// The whole drive index is stored, so every later folder opens instantly.
/// Returns `None` when the drive cannot be read or the folder was trimmed out
/// of the tree, and the caller falls back to the walk.
pub fn scan_mft_subtree(
    path: &str,
    progress: Option<std::sync::Arc<ScanProgress>>,
) -> Option<ScanResult> {
    scan_mft_folder(path, progress, false)
}

/// Like [`scan_mft_subtree`], but also stores the whole drive index, so every
/// later folder (even in an unprivileged process) opens from it directly.
pub fn scan_mft_subtree_indexed(
    path: &str,
    progress: Option<std::sync::Arc<ScanProgress>>,
) -> Option<ScanResult> {
    scan_mft_folder(path, progress, true)
}

fn scan_mft_folder(
    path: &str,
    progress: Option<std::sync::Arc<ScanProgress>>,
    keep_index: bool,
) -> Option<ScanResult> {
    let drive = volume_of(path)?;
    if std::fs::File::open(format!("\\\\.\\{drive}")).is_err() {
        return None;
    }
    // The drive root is the cache key everything else is stored under.
    let root = format!("{drive}\\");
    let scan = scan_mft(&root, progress)?;
    if keep_index {
        crate::cache::save(&scan);
    }
    if same_path(&scan.root.path, path) {
        return Some(scan);
    }
    let node = find_node(&scan.root, path)?;
    Some(crate::scan::subtree_result(node.clone()))
}

/// The drive of any path, not just of a drive root: `D:\Work` gives `D:`.
fn volume_of(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        Some(path[..2].to_ascii_uppercase())
    } else {
        None
    }
}

fn same_path(left: &str, right: &str) -> bool {
    left.trim_end_matches(['\\', '/'])
        .eq_ignore_ascii_case(right.trim_end_matches(['\\', '/']))
}

/// Depth-first lookup of one folder in the tree.
fn find_node<'a>(node: &'a ScanNode, path: &str) -> Option<&'a ScanNode> {
    if same_path(&node.path, path) {
        return Some(node);
    }
    node.children
        .iter()
        .find_map(|child| find_node(child, path))
}

/// One named record from the MFT, flat, for the quick-search name index.
#[derive(Clone, Debug)]
pub struct MftNameEntry {
    /// This record's number.
    pub record: u64,
    /// The parent folder's record number.
    pub parent: u64,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
}

/// Read the whole MFT as a flat name list. `None` for non-NTFS volumes or
/// when the volume cannot be read; the caller falls back to a folder walk.
pub fn index_entries(path: &str) -> Option<Vec<MftNameEntry>> {
    let drive = drive_root(path)?;
    let mut volume = File::open(format!("\\\\.\\{drive}")).ok()?;
    let mut boot = [0u8; 512];
    volume.read_exact(&mut boot).ok()?;
    let info = parse_boot_sector(&boot)?;
    volume.seek(SeekFrom::Start(info.mft_offset())).ok()?;
    let mut first = vec![0u8; MFT_RECORD_SIZE];
    volume.read_exact(&mut first).ok()?;
    if !apply_fixups(&mut first, info.bytes_per_sector as usize) {
        return None;
    }
    let (data_size, extents) = data_attribute(&first)?;
    let (mut records, _) = parse_extents(
        &mut volume,
        info.cluster_size(),
        &extents,
        data_size,
        info.bytes_per_sector as usize,
        None,
    )?;
    merge_extensions(&mut records);
    let mut entries = Vec::new();
    for (record_index, record) in records.into_iter().enumerate() {
        let Some(record) = record else {
            continue;
        };
        if record.base != 0 || record.name.is_empty() {
            continue;
        }
        entries.push(MftNameEntry {
            record: record_index as u64,
            parent: record.parent,
            name: record.name,
            is_dir: record.is_dir,
            size: record.size,
        });
    }
    Some(entries)
}

/// The volume's current USN journal position, when it can be read. Lets a
/// stored name index tell whether the disk changed since it was written.
pub fn journal_mark(path: &str) -> Option<JournalMark> {
    let drive = drive_root(path)?;
    let volume = File::open(format!("\\\\.\\{drive}")).ok()?;
    query_journal(&volume)
}

/// Fold `$ATTRIBUTE_LIST` extension records into their base record. Without
/// this a file whose `$DATA` lives in an extension counts as zero bytes.
fn merge_extensions(records: &mut [Option<Record>]) {
    for index in 0..records.len() {
        let Some(base) = records[index].as_ref().map(|record| record.base as usize) else {
            continue;
        };
        if base == 0 || base >= records.len() || base == index {
            continue;
        }
        let Some(extension) = records[index].take() else {
            continue;
        };
        if let Some(Some(record)) = records.get_mut(base) {
            record.allocated = record.allocated.saturating_add(extension.allocated);
            if record.size == 0 && !record.is_dir {
                record.size = extension.size;
            }
        }
    }
}

/// "C:" for "C:\", "C:", "c:/..." and nothing for deeper paths.
pub fn drive_root(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    if bytes.len() < 2 || bytes[1] != b':' || !bytes[0].is_ascii_alphabetic() {
        return None;
    }
    let rest = path[2..].trim_matches(['\\', '/']);
    if !rest.is_empty() {
        return None;
    }
    Some(path[..2].to_ascii_uppercase())
}

/// True when a raw volume handle can be opened for this drive root. Opening
/// one needs administrator rights on Windows.
pub fn has_volume_access(path: &str) -> bool {
    #[cfg(windows)]
    {
        let Some(drive) = drive_root(path) else {
            return false;
        };
        std::fs::File::open(format!("\\\\.\\{drive}")).is_ok()
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

/// The change journal position, read from the volume handle.
#[cfg(windows)]
fn query_journal(volume: &File) -> Option<JournalMark> {
    use std::os::windows::io::AsRawHandle;

    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::IO::DeviceIoControl;

    // FSCTL_QUERY_USN_JOURNAL
    const FSCTL_QUERY_USN_JOURNAL: u32 = 0x0009_00f4;
    let mut output = [0u8; 128];
    let mut returned = 0u32;
    unsafe {
        DeviceIoControl(
            HANDLE(volume.as_raw_handle() as _),
            FSCTL_QUERY_USN_JOURNAL,
            None,
            0,
            Some(output.as_mut_ptr() as *mut _),
            output.len() as u32,
            Some(&mut returned),
            None,
        )
        .ok()?;
    }
    // USN_JOURNAL_DATA_V0: journal id at 0, first USN at 8, next USN at 16.
    if returned < 24 {
        return None;
    }
    Some(JournalMark {
        id: u64::from_le_bytes(output[0..8].try_into().ok()?),
        next_usn: i64::from_le_bytes(output[16..24].try_into().ok()?),
    })
}

#[cfg(not(windows))]
fn query_journal(_volume: &File) -> Option<JournalMark> {
    None
}

fn parse_boot_sector(bytes: &[u8]) -> Option<BootInfo> {
    if bytes.len() < 0x38 || &bytes[3..11] != b"NTFS    " {
        return None;
    }
    let bytes_per_sector = u32::from(u16::from_le_bytes([bytes[0x0b], bytes[0x0c]]));
    let sectors_per_cluster = u32::from(bytes[0x0d]);
    let mft_lcn = u64::from_le_bytes(bytes[0x30..0x38].try_into().ok()?);
    if bytes_per_sector == 0 || sectors_per_cluster == 0 || mft_lcn == 0 {
        return None;
    }
    Some(BootInfo {
        bytes_per_sector,
        sectors_per_cluster,
        mft_lcn,
    })
}

/// Undo the update sequence array: the check value at the end of every sector
/// is replaced by the original bytes. Works in place, no allocation.
fn apply_fixups(bytes: &mut [u8], sector_size: usize) -> bool {
    if bytes.len() < 8 || sector_size == 0 {
        return false;
    }
    let usa_offset = usize::from(u16::from_le_bytes([bytes[4], bytes[5]]));
    let usa_count = usize::from(u16::from_le_bytes([bytes[6], bytes[7]]));
    if usa_count == 0 || usa_count > 8 || usa_offset + usa_count * 2 > bytes.len() {
        return false;
    }
    let mut usa = [0u8; 16];
    usa[..usa_count * 2].copy_from_slice(&bytes[usa_offset..usa_offset + usa_count * 2]);
    let check = u16::from_le_bytes([usa[0], usa[1]]);
    for index in 1..usa_count {
        let end = index * sector_size;
        if end < 2 || end > bytes.len() {
            return false;
        }
        let current = u16::from_le_bytes([bytes[end - 2], bytes[end - 1]]);
        if current != check {
            return false;
        }
        bytes[end - 2] = usa[index * 2];
        bytes[end - 1] = usa[index * 2 + 1];
    }
    true
}

/// The `$DATA` attribute of the `$MFT` itself: total size and cluster runs.
fn data_attribute(record: &[u8]) -> Option<(u64, Vec<(u64, u64)>)> {
    let attr_offset = usize::from(u16::from_le_bytes([record[0x14], record[0x15]]));
    let mut offset = attr_offset;
    while offset + 8 <= record.len() {
        let type_code = u32::from_le_bytes(record[offset..offset + 4].try_into().ok()?);
        if type_code == 0xffff_ffff {
            break;
        }
        let length = u32::from_le_bytes(record[offset + 4..offset + 8].try_into().ok()?) as usize;
        if length < 8 || offset + length > record.len() {
            break;
        }
        let non_resident = record[offset + 8] == 1;
        if type_code == 0x80 && non_resident {
            let run_offset = usize::from(u16::from_le_bytes([
                record[offset + 0x20],
                record[offset + 0x21],
            ]));
            let data_size =
                u64::from_le_bytes(record[offset + 0x30..offset + 0x38].try_into().ok()?);
            let runs = &record[offset + run_offset..offset + length];
            return Some((data_size, parse_runs(runs)));
        }
        offset += length;
    }
    None
}

/// Decode a runlist into (first cluster, cluster count) extents.
fn parse_runs(runs: &[u8]) -> Vec<(u64, u64)> {
    let mut extents = Vec::new();
    let mut lcn: i64 = 0;
    let mut position = 0;
    while position < runs.len() {
        let header = runs[position];
        position += 1;
        if header == 0 {
            break;
        }
        let length_size = usize::from(header & 0x0f);
        let offset_size = usize::from(header >> 4);
        if position + length_size + offset_size > runs.len() {
            break;
        }
        let mut length = 0u64;
        for index in 0..length_size {
            length |= u64::from(runs[position + index]) << (8 * index);
        }
        position += length_size;
        let mut delta = 0i64;
        for index in 0..offset_size {
            delta |= i64::from(runs[position + index]) << (8 * index);
        }
        if offset_size > 0 && runs[position + offset_size - 1] & 0x80 != 0 {
            delta |= (!0i64) << (8 * offset_size);
        }
        position += offset_size;
        if offset_size > 0 {
            lcn = lcn.saturating_add(delta);
            extents.push((lcn.max(0) as u64, length));
        }
    }
    extents
}

/// Stream the `$MFT` extents and parse records as they arrive. The volume is
/// read on its own thread so disk IO and record parsing overlap instead of
/// taking turns. Reads the whole table - no size cap.
fn parse_extents(
    volume: &mut File,
    cluster_size: u64,
    extents: &[(u64, u64)],
    data_size: u64,
    sector_size: usize,
    progress: Option<std::sync::Arc<ScanProgress>>,
) -> Option<(Vec<Option<Record>>, Option<(u64, Vec<(u64, u64)>)>)> {
    let (sender, receiver) = std::sync::mpsc::sync_channel::<Vec<u8>>(4);
    let mut records: Vec<Option<Record>> = Vec::new();
    let mut bitmap = None;
    let mut failed = false;
    std::thread::scope(|scope| {
        scope.spawn(move || {
            let mut read_total = 0u64;
            for (lcn, count) in extents {
                if read_total >= data_size {
                    break;
                }
                if volume
                    .seek(SeekFrom::Start(lcn.saturating_mul(cluster_size)))
                    .is_err()
                {
                    return;
                }
                let mut remaining = count.saturating_mul(cluster_size);
                while remaining > 0 && read_total < data_size {
                    let want = remaining.min(32 * 1024 * 1024).min(data_size - read_total) as usize;
                    let mut chunk = vec![0u8; want];
                    if volume.read_exact(&mut chunk).is_err() {
                        return;
                    }
                    read_total += want as u64;
                    remaining -= want as u64;
                    if let Some(progress) = &progress {
                        progress.add_bytes(want as u64);
                    }
                    if sender.send(chunk).is_err() {
                        return;
                    }
                }
            }
        });
        for mut chunk in receiver {
            // Where $Bitmap would be in this chunk, if anywhere.
            let bitmap_slot = BITMAP_RECORD
                .checked_sub(records.len())
                .filter(|offset| *offset < chunk.len() / MFT_RECORD_SIZE);
            let parsed: Vec<Option<Record>> = chunk
                .par_chunks_mut(MFT_RECORD_SIZE)
                .map(|record| {
                    if &record[0..4] != b"FILE" {
                        return None;
                    }
                    if !apply_fixups(record, sector_size) {
                        return None;
                    }
                    parse_record(record, cluster_size)
                })
                .collect();
            records.extend(parsed);
            // The chunk was fixed up in place: $Bitmap's $DATA runlist can be
            // read straight from it.
            if let Some(offset) = bitmap_slot {
                let start = offset * MFT_RECORD_SIZE;
                bitmap = data_attribute(&chunk[start..start + MFT_RECORD_SIZE]);
            }
        }
        failed = records.is_empty();
    });
    if failed {
        return None;
    }
    Some((records, bitmap))
}

/// The volume's used space, from NTFS's one-bit-per-cluster `$Bitmap`.
fn read_bitmap_used(
    volume: &mut File,
    cluster_size: u64,
    extents: &[(u64, u64)],
    data_size: u64,
) -> Option<u64> {
    const MAX_BITMAP_BYTES: u64 = 128 * 1024 * 1024;
    let cap = data_size.min(MAX_BITMAP_BYTES);
    let mut used_clusters = 0u64;
    let mut read_total = 0u64;
    for (lcn, count) in extents {
        if read_total >= cap {
            break;
        }
        volume
            .seek(SeekFrom::Start(lcn.saturating_mul(cluster_size)))
            .ok()?;
        let mut remaining = count.saturating_mul(cluster_size);
        while remaining > 0 && read_total < cap {
            let want = remaining.min(4 * 1024 * 1024).min(cap - read_total) as usize;
            let mut chunk = vec![0u8; want];
            volume.read_exact(&mut chunk).ok()?;
            used_clusters += chunk
                .iter()
                .map(|byte| u64::from(byte.count_ones()))
                .sum::<u64>();
            read_total += want as u64;
            remaining -= want as u64;
        }
    }
    Some(used_clusters.saturating_mul(cluster_size))
}

fn parse_record(bytes: &[u8], cluster_size: u64) -> Option<Record> {
    if bytes.len() < 0x30 || &bytes[0..4] != b"FILE" {
        return None;
    }
    let flags = u16::from_le_bytes([bytes[0x16], bytes[0x17]]);
    if flags & 0x1 == 0 {
        return None;
    }
    let is_dir = flags & 0x2 != 0;
    // A non-zero base reference means this record continues another one.
    let base = u64::from_le_bytes(bytes[0x20..0x28].try_into().ok()?) & 0x0000_ffff_ffff_ffff;
    let attr_offset = usize::from(u16::from_le_bytes([bytes[0x14], bytes[0x15]]));
    let mut best: Option<(u8, Record)> = None;
    let mut data_size: Option<u64> = None;
    let mut allocated = 0u64;
    let mut streams = 0u32;
    let mut sparse = false;
    let mut compressed = false;
    let mut offset = attr_offset;
    while offset + 8 <= bytes.len() {
        let type_code = u32::from_le_bytes(bytes[offset..offset + 4].try_into().ok()?);
        if type_code == 0xffff_ffff {
            break;
        }
        let length = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().ok()?) as usize;
        if length < 8 || offset + length > bytes.len() {
            break;
        }
        match type_code {
            0x30 => {
                let value_length =
                    u32::from_le_bytes(bytes[offset + 0x10..offset + 0x14].try_into().ok()?)
                        as usize;
                let value_offset = usize::from(u16::from_le_bytes([
                    bytes[offset + 0x14],
                    bytes[offset + 0x15],
                ]));
                let value = &bytes[offset + value_offset..offset + length];
                if value.len() >= 0x42 && value_length >= 0x42 {
                    let parent =
                        u64::from_le_bytes(value[0..8].try_into().ok()?) & 0x0000_ffff_ffff_ffff;
                    let modified =
                        filetime_seconds(u64::from_le_bytes(value[0x18..0x20].try_into().ok()?));
                    let size = u64::from_le_bytes(value[0x30..0x38].try_into().ok()?);
                    let file_attributes = u32::from_le_bytes(value[0x38..0x3C].try_into().ok()?);
                    sparse |= file_attributes & 0x200 != 0;
                    compressed |= file_attributes & 0x800 != 0;
                    let name_len = usize::from(value[0x40]);
                    let namespace = value[0x41];
                    let rank = match namespace {
                        1 | 3 => 0,
                        0 => 1,
                        _ => 2, // DOS 8.3 name
                    };
                    let better = best
                        .as_ref()
                        .map(|(best_rank, _)| rank < *best_rank)
                        .unwrap_or(true);
                    // Only build the string when this name actually wins.
                    if better && name_len > 0 {
                        let name: String = std::char::decode_utf16((0..name_len).map(|index| {
                            u16::from_le_bytes([value[0x42 + index * 2], value[0x43 + index * 2]])
                        }))
                        .map(|unit| unit.unwrap_or('\u{fffd}'))
                        .collect();
                        if !name.is_empty() {
                            best = Some((
                                rank,
                                Record {
                                    parent,
                                    name,
                                    size,
                                    allocated: 0,
                                    modified,
                                    is_dir,
                                    streams: 0,
                                    sparse: false,
                                    compressed: false,
                                    base: 0,
                                },
                            ));
                        }
                    }
                }
            }
            0x80 | 0xa0 => {
                let non_resident = bytes[offset + 8] == 1;
                let attribute_flags =
                    u16::from_le_bytes([bytes[offset + 0x0C], bytes[offset + 0x0D]]);
                sparse |= attribute_flags & 0x8000 != 0;
                compressed |= attribute_flags & 0x0001 != 0;
                if type_code == 0x80 && bytes[offset + 9] > 0 {
                    streams += 1;
                }
                if non_resident {
                    allocated = allocated.saturating_add(stream_allocation(
                        bytes,
                        offset,
                        length,
                        cluster_size,
                    ));
                }
                // Unnamed $DATA: its real size (resident: the value length,
                // non-resident: the header field, VCN 0 only).
                if type_code == 0x80 && bytes[offset + 9] == 0 {
                    let size = if non_resident {
                        if u64::from_le_bytes(bytes[offset + 0x10..offset + 0x18].try_into().ok()?)
                            != 0
                        {
                            None // not the first fragment
                        } else {
                            Some(u64::from_le_bytes(
                                bytes[offset + 0x30..offset + 0x38].try_into().ok()?,
                            ))
                        }
                    } else {
                        Some(u64::from(u32::from_le_bytes(
                            bytes[offset + 0x10..offset + 0x14].try_into().ok()?,
                        )))
                    };
                    if let Some(size) = size {
                        data_size = Some(size);
                    }
                }
            }
            _ => {}
        }
        offset += length;
    }

    if base != 0 {
        // Extension record: no tree entry of its own, just data for the base.
        return Some(Record {
            parent: 0,
            name: String::new(),
            size: data_size.unwrap_or(0),
            allocated,
            modified: 0,
            is_dir,
            streams: 0,
            sparse: false,
            compressed: false,
            base,
        });
    }

    best.map(|(_, mut record)| {
        record.allocated = allocated;
        record.streams = streams;
        record.sparse = sparse;
        record.compressed = compressed;
        if record.is_dir {
            record.size = 0;
        } else if let Some(size) = data_size {
            record.size = size;
        }
        record
    })
}

/// Bytes one non-resident attribute fragment occupies on disk: the clusters
/// its runlist maps to a real location, holes left out.
fn stream_allocation(bytes: &[u8], offset: usize, length: usize, cluster_size: u64) -> u64 {
    if cluster_size == 0 || offset + 0x20 > bytes.len() {
        return 0;
    }
    let run_offset = usize::from(u16::from_le_bytes([
        bytes[offset + 0x20],
        bytes[offset + 0x21],
    ]));
    let end = offset + length;
    if run_offset < 0x40 || run_offset >= length || end > bytes.len() {
        return 0;
    }
    parse_runs(&bytes[offset + run_offset..end])
        .iter()
        .map(|(_, count)| *count)
        .sum::<u64>()
        .saturating_mul(cluster_size)
}

/// FILETIME (100 ns ticks since 1601) to Unix seconds.
fn filetime_seconds(filetime: u64) -> u64 {
    const EPOCH_DIFF: u64 = 11_644_473_600;
    (filetime / 10_000_000).saturating_sub(EPOCH_DIFF)
}

fn build_result(records: &[Option<Record>], elapsed: Duration, drive: &str) -> Option<ScanResult> {
    const ROOT_RECORD: usize = 5;
    if records.get(ROOT_RECORD)?.is_none() {
        return None;
    }
    let (offsets, child_indices) = child_map(records);

    // Each top-level folder is an independent subtree: build them in parallel.
    let direct: Vec<u32> =
        child_indices[offsets[ROOT_RECORD] as usize..offsets[ROOT_RECORD + 1] as usize].to_vec();
    let parts: Vec<(ScanNode, Totals)> = direct
        .par_iter()
        .filter_map(|child_index| {
            let mut totals = Totals::default();
            let mut path = drive.to_string();
            let node = build_node(
                *child_index as usize,
                records,
                &offsets,
                &child_indices,
                &mut totals,
                1,
                &mut path,
            )?;
            Some((node, totals))
        })
        .collect();

    let mut totals = Totals::default();
    totals.dirs += 1;
    let root_modified = records
        .get(ROOT_RECORD)
        .and_then(|record| record.as_ref())
        .map(|record| record.modified)
        .unwrap_or(0);
    let mut root = ScanNode {
        name: drive.to_string(),
        path: drive.to_string(),
        size: 0,
        allocated: 0,
        files: 0,
        dirs: 0,
        modified: root_modified,
        is_dir: true,
        children: Vec::new(),
        omitted: 0,
    };
    for (node, part) in parts {
        root.size = root.size.saturating_add(node.size);
        root.allocated = root.allocated.saturating_add(node.allocated);
        root.files = root.files.saturating_add(node.files);
        if node.is_dir {
            root.dirs = root.dirs.saturating_add(1).saturating_add(node.dirs);
        }
        root.children.push(node);
        totals.merge(part);
    }
    root.children.sort_by(|a, b| b.size.cmp(&a.size));
    if root.children.len() > MAX_CHILDREN {
        root.omitted = root.children.len() - MAX_CHILDREN;
        root.children.truncate(MAX_CHILDREN);
    }

    let mut extensions: Vec<_> = totals.extensions.into_iter().collect();
    extensions.sort_by(|a, b| b.1.0.cmp(&a.1.0));
    let mut largest: Vec<FileStat> = totals
        .largest
        .iter()
        .map(|Reverse((size, name, path, modified))| FileStat {
            name: name.clone(),
            path: path.clone(),
            size: *size,
            modified: *modified,
        })
        .collect();
    largest.sort_by(|a, b| b.size.cmp(&a.size));
    let mut oldest: Vec<FileStat> = totals
        .oldest
        .iter()
        .map(|(modified, name, path, size)| FileStat {
            name: name.clone(),
            path: path.clone(),
            size: *size,
            modified: *modified,
        })
        .collect();
    oldest.sort_by(|a, b| a.modified.cmp(&b.modified));

    // Files whose data is sparse or compressed, and extra named streams.
    let mut sparse = 0u64;
    let mut compressed = 0u64;
    let mut streams = 0u64;
    for record in records.iter().flatten() {
        if record.base != 0 || record.is_dir {
            continue;
        }
        if record.sparse {
            sparse += 1;
        }
        if record.compressed {
            compressed += 1;
        }
        streams += u64::from(record.streams);
    }

    Some(ScanResult {
        total: root.size,
        allocated: root.allocated,
        volume_used: None,
        root,
        files: totals.files,
        dirs: totals.dirs,
        errors: 0,
        truncated: false,
        skipped: Vec::new(),
        elapsed,
        index_age: None,
        extensions: extensions
            .into_iter()
            .map(|(extension, (size, files))| crate::scan::ExtensionStat {
                extension,
                size,
                files,
            })
            .collect(),
        largest_files: largest,
        oldest_files: oldest,
        journal: None,
        cached: false,
        sparse,
        compressed,
        streams,
        source_mft: true,
    })
}

#[derive(Default)]
struct Totals {
    files: u64,
    dirs: u64,
    extensions: BTreeMap<String, (u64, u64)>,
    largest: BinaryHeap<Reverse<(u64, String, String, u64)>>,
    oldest: BinaryHeap<(u64, String, String, u64)>,
}

impl Totals {
    fn merge(&mut self, other: Totals) {
        self.files += other.files;
        self.dirs += other.dirs;
        for (extension, (size, files)) in other.extensions {
            let entry = self.extensions.entry(extension).or_insert((0, 0));
            entry.0 = entry.0.saturating_add(size);
            entry.1 += files;
        }
        for item in other.largest {
            self.largest.push(item);
        }
        while self.largest.len() > MAX_LARGEST_FILES {
            self.largest.pop();
        }
        for item in other.oldest {
            self.oldest.push(item);
        }
        while self.oldest.len() > MAX_LARGEST_FILES {
            self.oldest.pop();
        }
    }
}

/// Compact child index: the children of record `i` are
/// `children[offsets[i]..offsets[i + 1]]`. One flat allocation beats a Vec per
/// record.
fn child_map(records: &[Option<Record>]) -> (Vec<u32>, Vec<u32>) {
    let mut counts = vec![0u32; records.len()];
    for (index, record) in records.iter().enumerate() {
        if let Some(record) = record {
            let parent = record.parent as usize;
            if parent < records.len() && parent != index {
                counts[parent] += 1;
            }
        }
    }
    let mut offsets = vec![0u32; records.len() + 1];
    for index in 0..records.len() {
        offsets[index + 1] = offsets[index] + counts[index];
    }
    let mut cursor = offsets.clone();
    let mut children = vec![0u32; *offsets.last().unwrap_or(&0) as usize];
    for (index, record) in records.iter().enumerate() {
        if let Some(record) = record {
            let parent = record.parent as usize;
            if parent < records.len() && parent != index {
                children[cursor[parent] as usize] = index as u32;
                cursor[parent] += 1;
            }
        }
    }
    (offsets, children)
}

fn build_node(
    index: usize,
    records: &[Option<Record>],
    offsets: &[u32],
    child_indices: &[u32],
    totals: &mut Totals,
    depth: usize,
    path: &mut String,
) -> Option<ScanNode> {
    let record = records.get(index)?.as_ref()?;
    if depth > MAX_DEPTH {
        return None;
    }
    // One path buffer for the whole subtree: push, recurse, truncate.
    let base = path.len();
    if !path.is_empty() {
        path.push('\\');
    }
    path.push_str(&record.name);
    let mut node = ScanNode {
        name: record.name.clone(),
        path: path.clone(),
        size: 0,
        allocated: record.allocated,
        files: 0,
        dirs: 0,
        modified: record.modified,
        is_dir: record.is_dir,
        children: Vec::new(),
        omitted: 0,
    };
    if record.is_dir {
        totals.dirs += 1;
        let start = offsets.get(index).copied().unwrap_or(0) as usize;
        let end = offsets.get(index + 1).copied().unwrap_or(start as u32) as usize;
        for child_index in &child_indices[start..end] {
            if let Some(child) = build_node(
                *child_index as usize,
                records,
                offsets,
                child_indices,
                totals,
                depth + 1,
                path,
            ) {
                node.size = node.size.saturating_add(child.size);
                node.allocated = node.allocated.saturating_add(child.allocated);
                node.files = node.files.saturating_add(child.files);
                if child.is_dir {
                    node.dirs = node.dirs.saturating_add(1).saturating_add(child.dirs);
                }
                node.children.push(child);
            }
        }
        node.children.sort_by(|a, b| b.size.cmp(&a.size));
        if node.children.len() > MAX_CHILDREN {
            node.omitted = node.children.len() - MAX_CHILDREN;
            node.children.truncate(MAX_CHILDREN);
        }
    } else {
        totals.files += 1;
        node.size = record.size;
        node.files = 1;
        let extension = Path::new(&record.name)
            .extension()
            .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_else(|| "(none)".to_string());
        let stat = totals.extensions.entry(extension).or_insert((0, 0));
        stat.0 = stat.0.saturating_add(record.size);
        stat.1 += 1;
        push_largest(
            &mut totals.largest,
            &record.name,
            path.as_str(),
            record.size,
            record.modified,
        );
        push_oldest(
            &mut totals.oldest,
            &record.name,
            path.as_str(),
            record.size,
            record.modified,
        );
    }
    path.truncate(base);
    Some(node)
}

fn push_largest(
    heap: &mut BinaryHeap<Reverse<(u64, String, String, u64)>>,
    name: &str,
    path: &str,
    size: u64,
    modified: u64,
) {
    let qualifies =
        heap.len() < MAX_LARGEST_FILES || heap.peek().is_some_and(|smallest| smallest.0.0 < size);
    if qualifies {
        heap.push(Reverse((
            size,
            name.to_string(),
            path.to_string(),
            modified,
        )));
        if heap.len() > MAX_LARGEST_FILES {
            heap.pop();
        }
    }
}

fn push_oldest(
    heap: &mut BinaryHeap<(u64, String, String, u64)>,
    name: &str,
    path: &str,
    size: u64,
    modified: u64,
) {
    if modified == 0 {
        return;
    }
    let qualifies =
        heap.len() < MAX_LARGEST_FILES || heap.peek().is_some_and(|newest| newest.0 > modified);
    if qualifies {
        heap.push((modified, name.to_string(), path.to_string(), size));
        if heap.len() > MAX_LARGEST_FILES {
            heap.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_record(name: &str, parent: u64, size: u64, is_dir: bool) -> Vec<u8> {
        let mut bytes = vec![0u8; MFT_RECORD_SIZE];
        bytes[0..4].copy_from_slice(b"FILE");
        bytes[4..6].copy_from_slice(&0x30u16.to_le_bytes());
        bytes[6..8].copy_from_slice(&3u16.to_le_bytes());
        bytes[0x14..0x16].copy_from_slice(&0x38u16.to_le_bytes());
        bytes[0x16..0x18].copy_from_slice(&(if is_dir { 3u16 } else { 1u16 }).to_le_bytes());
        bytes[0x30] = 0xaa;
        bytes[0x31] = 0xaa;
        bytes[0x32] = 1;
        bytes[0x33] = 2;
        bytes[0x34] = 1;
        bytes[0x35] = 2;
        bytes[510] = 0xaa;
        bytes[511] = 0xaa;
        bytes[1022] = 0xaa;
        bytes[1023] = 0xaa;

        let offset = 0x38;
        let units: Vec<u16> = name.encode_utf16().collect();
        let value_len = 0x42 + units.len() * 2;
        let attr_len = (0x18 + value_len + 7) & !7;
        bytes[offset..offset + 4].copy_from_slice(&0x30u32.to_le_bytes());
        bytes[offset + 4..offset + 8].copy_from_slice(&(attr_len as u32).to_le_bytes());
        bytes[offset + 0x10..offset + 0x14].copy_from_slice(&(value_len as u32).to_le_bytes());
        bytes[offset + 0x14..offset + 0x16].copy_from_slice(&0x18u16.to_le_bytes());
        let value = offset + 0x18;
        bytes[value..value + 8].copy_from_slice(&parent.to_le_bytes());
        bytes[value + 0x18..value + 0x20]
            .copy_from_slice(&132_800_000_000_000_000u64.to_le_bytes());
        bytes[value + 0x30..value + 0x38].copy_from_slice(&size.to_le_bytes());
        bytes[value + 0x40] = units.len() as u8;
        bytes[value + 0x41] = 1;
        for (index, unit) in units.iter().enumerate() {
            bytes[value + 0x42 + index * 2..value + 0x44 + index * 2]
                .copy_from_slice(&unit.to_le_bytes());
        }
        let end = offset + attr_len;
        bytes[end..end + 4].copy_from_slice(&0xffff_ffffu32.to_le_bytes());
        bytes
    }

    #[test]
    fn boot_sector_fields_are_read() {
        let mut boot = [0u8; 512];
        boot[3..11].copy_from_slice(b"NTFS    ");
        boot[0x0b..0x0d].copy_from_slice(&512u16.to_le_bytes());
        boot[0x0d] = 8;
        boot[0x30..0x38].copy_from_slice(&4u64.to_le_bytes());
        let info = parse_boot_sector(&boot).unwrap();
        assert_eq!(info.bytes_per_sector, 512);
        assert_eq!(info.sectors_per_cluster, 8);
        assert_eq!(info.cluster_size(), 4096);
        assert_eq!(info.mft_offset(), 16384);
    }

    #[test]
    fn a_file_record_is_parsed_after_fixups() {
        let mut bytes = sample_record("hello.txt", 5, 1234, false);
        assert!(apply_fixups(&mut bytes, 512));
        let record = parse_record(&bytes, 4096).unwrap();
        assert_eq!(record.name, "hello.txt");
        assert_eq!(record.parent, 5);
        assert_eq!(record.size, 1234);
        assert!(!record.is_dir);
        assert!(record.modified > 0);
    }

    #[test]
    fn directories_are_marked() {
        let mut bytes = sample_record("Windows", 5, 0, true);
        assert!(apply_fixups(&mut bytes, 512));
        let record = parse_record(&bytes, 4096).unwrap();
        assert!(record.is_dir);
        assert_eq!(record.name, "Windows");
    }

    #[test]
    fn data_runs_decode_signed_offsets() {
        // 1 cluster at LCN 4, then 2 clusters at LCN 7.
        let runs = [0x11, 0x01, 0x04, 0x11, 0x02, 0x03, 0x00];
        assert_eq!(parse_runs(&runs), vec![(4, 1), (7, 2)]);
    }

    #[test]
    fn mft_data_attribute_is_found() {
        let mut record = vec![0u8; MFT_RECORD_SIZE];
        record[0..4].copy_from_slice(b"FILE");
        record[0x14..0x16].copy_from_slice(&0x38u16.to_le_bytes());
        let offset = 0x38;
        record[offset..offset + 4].copy_from_slice(&0x80u32.to_le_bytes());
        record[offset + 4..offset + 8].copy_from_slice(&0x48u32.to_le_bytes());
        record[offset + 8] = 1;
        record[offset + 0x20..offset + 0x22].copy_from_slice(&0x40u16.to_le_bytes());
        record[offset + 0x30..offset + 0x38].copy_from_slice(&8192u64.to_le_bytes());
        record[offset + 0x40] = 0x21;
        record[offset + 0x41] = 0x02;
        record[offset + 0x42] = 0x04;
        record[offset + 0x43] = 0x00;
        record[offset + 0x44..offset + 0x48].copy_from_slice(&0xffff_ffffu32.to_le_bytes());
        let (size, extents) = data_attribute(&record).unwrap();
        assert_eq!(size, 8192);
        assert_eq!(extents, vec![(4, 2)]);
    }

    #[test]
    fn records_build_a_tree_from_the_root() {
        let mut records: Vec<Option<Record>> = vec![None; 8];
        records[5] = Some(Record {
            parent: 5,
            name: "C:".to_string(),
            size: 0,
            allocated: 0,
            modified: 0,
            streams: 0,
            sparse: false,
            compressed: false,
            base: 0,
            is_dir: true,
        });
        records[6] = Some(Record {
            parent: 5,
            name: "Users".to_string(),
            size: 0,
            allocated: 0,
            modified: 0,
            streams: 0,
            sparse: false,
            compressed: false,
            base: 0,
            is_dir: true,
        });
        records[7] = Some(Record {
            parent: 6,
            name: "a.txt".to_string(),
            size: 100,
            allocated: 4096,
            modified: 1_700_000_000,
            streams: 0,
            sparse: false,
            compressed: false,
            base: 0,
            is_dir: false,
        });
        let result = build_result(&records, Duration::default(), "C:").unwrap();
        assert_eq!(result.total, 100);
        assert_eq!(result.root.allocated, 4096);
        assert_eq!(result.files, 1);
        assert_eq!(result.dirs, 2);
        assert!(result.source_mft);
        assert_eq!(result.root.children[0].name, "Users");
        assert_eq!(result.root.children[0].children[0].name, "a.txt");
        assert_eq!(result.largest_files[0].size, 100);
        assert_eq!(result.extensions[0].extension, "txt");
    }

    #[test]
    fn non_drive_paths_are_not_mft_scanned() {
        assert_eq!(drive_root("C:\\"), Some("C:".to_string()));
        assert_eq!(drive_root("d:"), Some("D:".to_string()));
        assert_eq!(drive_root("C:\\Users\\x"), None);
        assert_eq!(drive_root("relative"), None);
    }

    #[test]
    fn folders_are_found_in_a_drive_tree() {
        assert_eq!(volume_of("D:\\Work\\x"), Some("D:".to_string()));
        assert_eq!(volume_of("c:"), Some("C:".to_string()));
        assert_eq!(volume_of("relative"), None);
        let root = ScanNode {
            name: "C:".to_string(),
            path: "C:\\".to_string(),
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
                children: Vec::new(),
                omitted: 0,
            }],
            omitted: 0,
        };
        assert!(find_node(&root, "c:\\users\\").is_some());
        assert!(find_node(&root, "C:\\Windows").is_none());
    }
}
