//! Low-disk warning rules and the once-a-day notification record.
//!
//! "Low" is a share of a fixed drive's size (5, 10 or 15 percent, or off),
//! with two absolute limits that a bare percentage gets wrong:
//!
//! - Volumes under 8 GiB are ignored: recovery and tool partitions are full
//!   by design, and a warning that is always on is one nobody reads.
//! - A drive with 100 GiB or more free is never called low. Ten percent of a
//!   4 TB disk is hundreds of gigabytes spare; warning then is noise.
//!
//! Only fixed drives are watched. Free space is read live for each check,
//! and the notification is shown at most once per drive per local day.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use dfe_core::{DriveInfo, DriveKind};

const GB: u64 = 1024 * 1024 * 1024;
const GB_F64: f64 = GB as f64;

/// Volumes smaller than this are never marked low.
pub const MIN_MONITORED_BYTES: u64 = 8 * GB;
/// A drive with at least this much free is never marked low.
pub const ROOMY_FREE_BYTES: u64 = 100 * GB;
/// The shares the warning can be set to, in percent. 0 is off.
pub const PERCENT_CHOICES: [u8; 4] = [0, 5, 10, 15];
/// On at 10 percent until someone changes it.
pub const DEFAULT_LOW_DISK_PERCENT: u8 = 10;

/// Exactly one of the offered shares, else the default. Never Off from a
/// fallback: switching a warning off is something a person does.
pub fn normalize_low_disk_percent(value: u8) -> u8 {
    if PERCENT_CHOICES.contains(&value) {
        value
    } else {
        DEFAULT_LOW_DISK_PERCENT
    }
}

/// One fixed drive that is running low on space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LowDrive {
    /// Drive letter with a colon, e.g. `C:`.
    pub drive: String,
    pub label: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
    pub percent_free: u32,
}

/// Whether `free_bytes` of `total_bytes` is low for `percent`.
pub fn is_low(total_bytes: u64, free_bytes: u64, percent: u8) -> bool {
    if percent == 0 {
        return false;
    }
    if total_bytes < MIN_MONITORED_BYTES {
        return false;
    }
    if free_bytes >= ROOMY_FREE_BYTES {
        return false;
    }
    // Exact comparison: `free < total * percent / 100` without flooring the
    // right side, so a fractional share still counts as low.
    (free_bytes as u128) * 100 < (total_bytes as u128) * (percent as u128)
}

fn percent_free(free_bytes: u64, total_bytes: u64) -> u32 {
    if total_bytes == 0 {
        return 0;
    }
    let rounded = ((free_bytes as u128) * 100 + (total_bytes as u128) / 2) / total_bytes as u128;
    rounded as u32
}

/// Evaluate one listed drive. `live_space` is a fresh `(free, total)` reading
/// when one was available; otherwise the figures the listing carried are used.
pub fn low_drive_from_info(
    info: &DriveInfo,
    percent: u8,
    live_space: Option<(u64, u64)>,
) -> Option<LowDrive> {
    if info.kind != DriveKind::Fixed {
        return None;
    }
    let (free_bytes, total_bytes) = match live_space {
        Some((free, total)) if total > 0 => (free, total),
        _ => (info.free_bytes, info.total_bytes),
    };
    if !is_low(total_bytes, free_bytes, percent) {
        return None;
    }
    Some(LowDrive {
        drive: info.name.clone(),
        label: info.label.clone().unwrap_or_default(),
        free_bytes,
        total_bytes,
        percent_free: percent_free(free_bytes, total_bytes),
    })
}

/// Evaluate the drives already held by the app, without touching the disk.
/// Used by the dashboard, which refreshes its drive list on its own beat.
pub fn low_drives_from_cached(drives: &[DriveInfo], percent: u8) -> Vec<LowDrive> {
    if percent == 0 {
        return Vec::new();
    }
    drives
        .iter()
        .filter_map(|info| low_drive_from_info(info, percent, None))
        .collect()
}

/// Live `(free, total)` bytes for a drive root such as `C:\`.
#[cfg(windows)]
pub fn read_drive_space(mount_point: &str) -> Option<(u64, u64)> {
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows::core::PCWSTR;

    let root: Vec<u16> = mount_point
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut available = 0u64;
    let mut total = 0u64;
    let mut free = 0u64;
    let result = unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(root.as_ptr()),
            Some(&mut available),
            Some(&mut total),
            Some(&mut free),
        )
    };
    (result.is_ok() && total > 0).then_some((available, total))
}

#[cfg(not(windows))]
pub fn read_drive_space(_mount_point: &str) -> Option<(u64, u64)> {
    None
}

/// Whether this process owns the window in front. The watcher stays quiet
/// while the app is being looked at, and a foreground window belonging to
/// any of this process's windows counts.
#[cfg(windows)]
pub fn app_window_is_foreground() -> bool {
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return false;
    }
    let mut process_id = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut process_id));
    }
    process_id == unsafe { GetCurrentProcessId() }
}

#[cfg(not(windows))]
pub fn app_window_is_foreground() -> bool {
    false
}

/// The fixed drives that are low for `percent` right now.
pub fn find_low_drives(percent: u8) -> Vec<LowDrive> {
    if percent == 0 {
        return Vec::new();
    }
    let drives = crate::drives::list_drives();
    drives
        .iter()
        .filter(|info| info.kind == DriveKind::Fixed)
        .filter_map(|info| {
            let live = read_drive_space(&info.mount_point);
            low_drive_from_info(info, percent, live)
        })
        .collect()
}

/// A figure always in gigabytes, one decimal at most ("10 GB", "11.5 GB").
pub fn format_gigabytes(bytes: u64) -> String {
    let text = format!("{:.1}", bytes as f64 / GB_F64);
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    format!("{trimmed} GB")
}

/// The notification's title and body.
pub fn low_disk_message(row: &LowDrive) -> (String, String) {
    (
        format!("Low disk space on {}", row.drive),
        format!(
            "{} free of {} ({}%). Open Disk File Explorer to free some up.",
            format_gigabytes(row.free_bytes),
            format_gigabytes(row.total_bytes),
            row.percent_free
        ),
    )
}

/// `YYYY-MM-DD` for a local calendar date.
pub fn format_local_day(year: u16, month: u16, day: u16) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

/// Today on the local clock: a day is the person's day, not UTC's.
#[cfg(windows)]
pub fn local_day_today() -> String {
    use windows::Win32::System::SystemInformation::GetLocalTime;

    let now = unsafe { GetLocalTime() };
    format_local_day(now.wYear, now.wMonth, now.wDay)
}

#[cfg(not(windows))]
pub fn local_day_today() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let z = (seconds / 86_400) as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year + if month <= 2 { 1 } else { 0 };
    format_local_day(year as u16, month as u16, day as u16)
}

/// Where the told-about days live: beside settings.json.
pub fn notified_path() -> Option<PathBuf> {
    crate::data_dir().map(|dir| dir.join("lowDiskNotified.json"))
}

fn is_valid_day(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..10].iter().all(u8::is_ascii_digit)
}

/// Which days each drive was last told about. Anything unrecognised reads
/// as "not told yet".
pub fn load_notified(path: &Path) -> BTreeMap<String, String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return BTreeMap::new();
    };
    let Some(object) = value.as_object() else {
        return BTreeMap::new();
    };
    let mut kept = BTreeMap::new();
    for (drive, day) in object {
        let valid_drive = drive.len() == 2 && {
            let bytes = drive.as_bytes();
            bytes[0].is_ascii_uppercase() && bytes[1] == b':'
        };
        let Some(day) = day.as_str() else {
            continue;
        };
        if valid_drive && is_valid_day(day) {
            kept.insert(drive.clone(), day.to_string());
        }
    }
    kept
}

/// Write the told-about days atomically, through a sibling temp file.
pub fn save_notified(path: &Path, notified: &BTreeMap<String, String>) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string(notified)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let mut temp_name = path.as_os_str().to_os_string();
    temp_name.push(format!(".{}.tmp", std::process::id()));
    let temp = PathBuf::from(temp_name);
    if let Err(error) = std::fs::write(&temp, text) {
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    if let Err(error) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

/// Notify about each low drive that has not been told about today. A drive
/// that was already told, a suppressed moment (the app is in front) or a
/// notification that could not be shown is not marked as told.
pub fn notify_low_drives(
    low: &[LowDrive],
    today: &str,
    can_notify: bool,
    notified: &mut BTreeMap<String, String>,
    mut notify: impl FnMut(&LowDrive) -> bool,
) -> bool {
    let mut changed = false;
    for row in low {
        if notified.get(&row.drive).map(String::as_str) == Some(today) {
            continue;
        }
        if !can_notify {
            continue;
        }
        if !notify(row) {
            continue;
        }
        notified.insert(row.drive.clone(), today.to_string());
        changed = true;
    }
    changed
}

/// Apply one watcher result, remembering what was told even if the file
/// cannot be read or written.
pub fn handle_low_drives(
    low: &[LowDrive],
    today: &str,
    can_notify: bool,
    store_path: Option<&Path>,
    told: &mut BTreeMap<String, String>,
    notify: impl FnMut(&LowDrive) -> bool,
) -> bool {
    if low.is_empty() {
        return false;
    }
    let mut notified = store_path.map(load_notified).unwrap_or_default();
    for (drive, day) in told.iter() {
        notified.insert(drive.clone(), day.clone());
    }
    let changed = notify_low_drives(low, today, can_notify, &mut notified, notify);
    if changed {
        *told = notified.clone();
        if let Some(path) = store_path {
            let _ = save_notified(path, &notified);
        }
    }
    changed
}

/// One watcher tick: read the drives and notify about any newly low one.
pub fn run_low_disk_tick(
    percent: u8,
    today: &str,
    can_notify: bool,
    store_path: Option<&Path>,
    told: &mut BTreeMap<String, String>,
    notify: impl FnMut(&LowDrive) -> bool,
) -> bool {
    if percent == 0 {
        return false;
    }
    let low = find_low_drives(percent);
    handle_low_drives(&low, today, can_notify, store_path, told, notify)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn info(name: &str, total: u64, free: u64, kind: DriveKind) -> DriveInfo {
        DriveInfo {
            name: name.into(),
            mount_point: format!("{name}\\"),
            label: None,
            file_system: Some("NTFS".into()),
            kind,
            total_bytes: total,
            free_bytes: free,
            available_bytes: free,
        }
    }

    fn low(drive: &str, free: u64, total: u64) -> LowDrive {
        LowDrive {
            drive: drive.into(),
            label: String::new(),
            free_bytes: free,
            total_bytes: total,
            percent_free: percent_free(free, total),
        }
    }

    fn temp_file(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("dfe-lowdisk-{name}-{}.json", std::process::id()))
    }

    #[test]
    fn thresholds_match_the_offered_shares() {
        let total = 200 * GB;
        assert!(!is_low(total, 1 * GB, 0));
        assert!(is_low(total, 9 * GB, 5));
        assert!(!is_low(total, 10 * GB, 5));
        assert!(is_low(total, 19 * GB, 10));
        assert!(!is_low(total, 20 * GB, 10));
        assert!(is_low(total, 29 * GB, 15));
        assert!(!is_low(total, 30 * GB, 15));
    }

    #[test]
    fn small_volumes_are_never_low() {
        assert!(!is_low(MIN_MONITORED_BYTES - 1, 0, 15));
        assert!(!is_low(7 * GB, 0, 10));
        assert!(is_low(MIN_MONITORED_BYTES, 0, 10));
    }

    #[test]
    fn roomy_drives_are_never_low() {
        let total = 4000 * GB;
        assert!(!is_low(total, ROOMY_FREE_BYTES, 15));
        assert!(!is_low(total, 300 * GB, 15));
        assert!(is_low(total, ROOMY_FREE_BYTES - 1, 15));
    }

    #[test]
    fn a_fractional_threshold_is_compared_exactly() {
        let total = MIN_MONITORED_BYTES + 7;
        let floor = (total as u128 * 5 / 100) as u64;
        assert!(is_low(total, floor, 5));
        assert!(!is_low(total, floor + 1, 5));
    }

    #[test]
    fn choices_normalize_to_the_default_never_off() {
        assert_eq!(normalize_low_disk_percent(0), 0);
        assert_eq!(normalize_low_disk_percent(5), 5);
        assert_eq!(normalize_low_disk_percent(10), 10);
        assert_eq!(normalize_low_disk_percent(15), 15);
        for invalid in [1, 7, 20, 100, 255] {
            assert_eq!(normalize_low_disk_percent(invalid), 10);
        }
    }

    #[test]
    fn drive_evaluation_uses_fixed_drives_and_live_space() {
        let fixed = info("C:", 200 * GB, 0, DriveKind::Fixed);
        let listed_low = low_drive_from_info(&fixed, 10, None);
        assert!(listed_low.is_some());
        let live_not_low = low_drive_from_info(&fixed, 10, Some((50 * GB, 200 * GB)));
        assert!(live_not_low.is_none());
        let roomy = info("D:", 1000 * GB, 100 * GB, DriveKind::Fixed);
        assert!(low_drive_from_info(&roomy, 15, None).is_none());
        let removable = info("E:", 200 * GB, 0, DriveKind::Removable);
        assert!(low_drive_from_info(&removable, 10, None).is_none());
        let cached = low_drives_from_cached(&[fixed, roomy], 10);
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].drive, "C:");
        assert_eq!(cached[0].percent_free, 0);
    }

    #[test]
    fn message_reads_in_gigabytes() {
        let row = low("C:", 10 * GB, 250 * GB);
        let (title, body) = low_disk_message(&row);
        assert_eq!(title, "Low disk space on C:");
        assert_eq!(
            body,
            "10 GB free of 250 GB (4%). Open Disk File Explorer to free some up."
        );
        assert_eq!(format_gigabytes(0), "0 GB");
        assert_eq!(format_gigabytes(3 * GB / 2), "1.5 GB");
        assert_eq!(format_gigabytes(12 * GB + GB / 2), "12.5 GB");
    }

    #[test]
    fn notified_store_round_trips_and_filters_bad_entries() {
        let path = temp_file("store");
        let _ = std::fs::remove_file(&path);
        let mut data = BTreeMap::new();
        data.insert("C:".to_string(), "2026-10-03".to_string());
        save_notified(&path, &data).unwrap();
        assert_eq!(load_notified(&path), data);
        let temp = {
            let mut name = path.as_os_str().to_os_string();
            name.push(format!(".{}.tmp", std::process::id()));
            PathBuf::from(name)
        };
        assert!(!temp.exists());

        std::fs::write(
            &path,
            r#"{"C:":"2026-10-03","D:":5,"../x":"2026-10-03","E:":"not a date"}"#,
        )
        .unwrap();
        let loaded = load_notified(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded.get("C:").map(String::as_str), Some("2026-10-03"));

        std::fs::write(&path, "[1,2]").unwrap();
        assert!(load_notified(&path).is_empty());
        std::fs::write(&path, "{\"C\": \"2026").unwrap();
        assert!(load_notified(&path).is_empty());
        assert!(load_notified(&temp_file("missing")).is_empty());
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn one_notification_per_drive_per_day_and_failures_do_not_consume_it() {
        let drives = vec![low("C:", 5 * GB, 100 * GB), low("D:", 5 * GB, 200 * GB)];
        let mut notified = BTreeMap::new();
        let mut shown = Vec::new();
        let changed = notify_low_drives(&drives, "2026-10-03", true, &mut notified, |row| {
            shown.push(row.drive.clone());
            row.drive == "C:"
        });
        assert!(changed);
        assert_eq!(shown, vec!["C:".to_string(), "D:".to_string()]);
        assert_eq!(notified.get("C:").map(String::as_str), Some("2026-10-03"));
        assert!(!notified.contains_key("D:"));

        let mut shown_again = Vec::new();
        let changed = notify_low_drives(&drives, "2026-10-03", true, &mut notified, |row| {
            shown_again.push(row.drive.clone());
            true
        });
        assert!(changed);
        assert_eq!(shown_again, vec!["D:".to_string()]);

        let mut suppressed = BTreeMap::new();
        let changed = notify_low_drives(&drives, "2026-10-04", false, &mut suppressed, |_| {
            panic!("must not notify while suppressed");
        });
        assert!(!changed);
        assert!(suppressed.is_empty());

        let next_day = notify_low_drives(&drives, "2026-10-04", true, &mut notified, |_| true);
        assert!(next_day);
        assert_eq!(notified.get("C:").map(String::as_str), Some("2026-10-04"));
        assert_eq!(notified.get("D:").map(String::as_str), Some("2026-10-04"));
    }

    #[test]
    fn handle_remembers_told_when_the_file_cannot_be_written() {
        let path = temp_file("unwritable-dir");
        let _ = std::fs::remove_file(&path);
        // A missing parent under a regular file cannot be created, so save fails.
        let blocker = temp_file("blocker");
        std::fs::write(&blocker, "x").unwrap();
        let bad_path = blocker.join("lowDiskNotified.json");

        let drives = vec![low("C:", 5 * GB, 100 * GB)];
        let mut told = BTreeMap::new();
        let mut calls = 0usize;
        let changed = handle_low_drives(
            &drives,
            "2026-10-03",
            true,
            Some(&bad_path),
            &mut told,
            |_| {
                calls += 1;
                true
            },
        );
        assert!(changed);
        assert_eq!(calls, 1);
        let changed = handle_low_drives(
            &drives,
            "2026-10-03",
            true,
            Some(&bad_path),
            &mut told,
            |_| {
                calls += 1;
                true
            },
        );
        assert!(!changed);
        assert_eq!(calls, 1);
        std::fs::remove_file(&blocker).ok();
        std::fs::remove_file(&path).ok();
    }
}
