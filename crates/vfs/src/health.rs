//! Physical-disk health: Windows' own verdict, reliability counters and the
//! drive's own NVMe SMART log.
//!
//! Two tiers, because Windows splits this data across two permission levels:
//!
//! - `Get-PhysicalDisk` answers unelevated: model, media type, bus type,
//!   capacity and Windows' health verdict.
//! - `Get-StorageReliabilityCounter` needs administrator rights for wear,
//!   temperature, power-on hours and error counts, so it sits in its own
//!   try/catch and leaves the counters `None` instead of failing the query.
//! - NVMe drives also answer their SMART / health log page (0x02) directly,
//!   unelevated, through an IOCTL with query-only access. The log page is the
//!   drive speaking for itself and wins over the Windows wrapper, which many
//!   drives barely populate.
//!
//! No number is ever invented. Life remaining is derived only from a real
//! wear reading; otherwise it stays `None` and the UI shows the health verdict.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DriveHealth {
    pub device_id: String,
    pub model: String,
    pub media_type: String,
    pub bus_type: String,
    pub size_bytes: u64,
    pub health: String,
    /// Wear percentage (NVMe "percentage used" or Windows `Wear`).
    pub wear: Option<u32>,
    /// `100 - wear`, clamped to 0..=100. Only when a real wear reading exists.
    pub life_remaining: Option<u32>,
    pub temperature: Option<u32>,
    pub power_on_hours: Option<u64>,
    pub read_errors: Option<u64>,
    pub write_errors: Option<u64>,
    /// True when the Windows reliability counters came back (needs admin).
    pub reliability_available: bool,
    /// True when the drive's own NVMe SMART log answered (no admin needed).
    pub smart_available: bool,
    /// Any NVMe critical warning flag is set.
    pub critical_warning: bool,
    pub available_spare: Option<u32>,
    pub power_cycles: Option<u64>,
    pub unsafe_shutdowns: Option<u64>,
    pub media_errors: Option<u64>,
}

/// One drive's NVMe SMART / Health Information log page (log page 0x02).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NvmeSmart {
    pub critical_warning: bool,
    pub temperature_c: Option<u32>,
    pub available_spare_percent: u32,
    pub percentage_used: u32,
    pub power_cycles: u64,
    pub power_on_hours: u64,
    pub unsafe_shutdowns: u64,
    pub media_errors: u64,
}

#[cfg(windows)]
pub fn drive_health() -> Vec<DriveHealth> {
    const SCRIPT: &str = r#"Get-PhysicalDisk | ForEach-Object { $d = $_; $rc = $null; try { $rc = $d | Get-StorageReliabilityCounter -ErrorAction Stop } catch {}; $wear = ''; $temp = ''; $hours = ''; $reads = ''; $writes = ''; if ($rc) { $wear = $rc.Wear; $temp = $rc.Temperature; $hours = $rc.PowerOnHours; $reads = $rc.ReadErrorsUncorrected; $writes = $rc.WriteErrorsUncorrected }; [string]::Join('|', @($d.DeviceId, $d.FriendlyName, $d.MediaType, $d.BusType, $d.Size, $d.HealthStatus, $wear, $temp, $hours, $reads, $writes)) }"#;
    let Ok(output) = crate::hidden_command("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .output()
    else {
        return Vec::new();
    };
    let mut disks = parse_health_lines(&String::from_utf8_lossy(&output.stdout));
    let smart = read_nvme_smart_all(&disks);
    for disk in &mut disks {
        if let Some(log) = smart.get(&disk.device_id) {
            apply_smart(disk, log);
        }
    }
    disks
}

#[cfg(not(windows))]
pub fn drive_health() -> Vec<DriveHealth> {
    Vec::new()
}

/// Ask for one UAC prompt, run the same query elevated through a short-lived
/// helper process and read the drives back from its output file. Returns
/// `None` when the person declines or the helper does not produce a result.
#[cfg(windows)]
pub fn drive_health_elevated() -> Option<Vec<DriveHealth>> {
    let exe = std::env::current_exe().ok()?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let out = std::env::temp_dir().join(format!("dfe-health-{}-{stamp}.json", std::process::id()));
    let launched = crate::run_elevated(
        &exe.to_string_lossy(),
        &[
            "--health-helper".to_string(),
            out.to_string_lossy().to_string(),
        ],
    );
    let disks = if launched {
        std::fs::read_to_string(&out)
            .ok()
            .and_then(|text| serde_json::from_str::<Vec<DriveHealth>>(&text).ok())
    } else {
        None
    };
    let _ = std::fs::remove_file(&out);
    disks
}

#[cfg(not(windows))]
pub fn drive_health_elevated() -> Option<Vec<DriveHealth>> {
    None
}

/// The body of `--health-helper <out>`: query every drive and write the
/// result as JSON for the waiting window.
pub fn run_health_helper(out: &std::path::Path) -> bool {
    let disks = drive_health();
    let Ok(text) = serde_json::to_string(&disks) else {
        return false;
    };
    std::fs::write(out, text).is_ok()
}

/// Read the SMART log page of every disk that reports an NVMe bus, keyed by
/// its `Get-PhysicalDisk` device id. A drive that does not answer is simply
/// absent, so the Windows figures stand on their own.
#[cfg(windows)]
fn read_nvme_smart_all(disks: &[DriveHealth]) -> std::collections::HashMap<String, NvmeSmart> {
    let mut result = std::collections::HashMap::new();
    for disk in disks {
        if !disk.bus_type.eq_ignore_ascii_case("nvme") {
            continue;
        }
        if let Some(log) = read_nvme_smart(&disk.device_id) {
            result.insert(disk.device_id.clone(), log);
        }
    }
    result
}

#[cfg(windows)]
fn read_nvme_smart(device_id: &str) -> Option<NvmeSmart> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::IO::DeviceIoControl;
    use windows::core::HSTRING;

    // IOCTL_STORAGE_QUERY_PROPERTY
    const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
    let path = HSTRING::from(format!("\\\\.\\PhysicalDrive{device_id}"));
    unsafe {
        // Access 0 is enough for a query-only IOCTL: that is why this needs
        // no elevation.
        let handle = CreateFileW(
            &path,
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
        .ok()?;
        // STORAGE_PROPERTY_QUERY followed by STORAGE_PROTOCOL_SPECIFIC_DATA.
        let mut buffer = [0u8; 560];
        buffer[0..4].copy_from_slice(&50u32.to_le_bytes()); // StorageDeviceProtocolSpecificProperty
        buffer[4..8].copy_from_slice(&0u32.to_le_bytes()); // PropertyStandardQuery
        buffer[8..12].copy_from_slice(&3u32.to_le_bytes()); // ProtocolTypeNvme
        buffer[12..16].copy_from_slice(&2u32.to_le_bytes()); // NVMeDataTypeLogPage
        buffer[16..20].copy_from_slice(&2u32.to_le_bytes()); // log page 0x02 = SMART
        buffer[24..28].copy_from_slice(&40u32.to_le_bytes()); // ProtocolDataOffset
        buffer[28..32].copy_from_slice(&512u32.to_le_bytes()); // ProtocolDataLength
        let mut returned = 0u32;
        let result = DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(buffer.as_ptr() as *const _),
            buffer.len() as u32,
            Some(buffer.as_mut_ptr() as *mut _),
            buffer.len() as u32,
            Some(&mut returned),
            None,
        );
        let _ = CloseHandle(handle);
        if result.is_err() || returned < 560 {
            return None;
        }
        // The 512-byte log page sits after the 48-byte descriptor.
        parse_nvme_smart_log(&buffer[48..560]).ok()
    }
}

/// Merge the drive's own SMART log over the Windows numbers. SMART wins on
/// wear: it is the drive speaking for itself.
pub(crate) fn apply_smart(disk: &mut DriveHealth, log: &NvmeSmart) {
    disk.wear = Some(log.percentage_used);
    disk.life_remaining = Some(life_remaining_from_wear(log.percentage_used));
    if log.temperature_c.is_some() {
        disk.temperature = log.temperature_c;
    }
    disk.power_on_hours = Some(log.power_on_hours);
    disk.power_cycles = Some(log.power_cycles);
    disk.unsafe_shutdowns = Some(log.unsafe_shutdowns);
    disk.media_errors = Some(log.media_errors);
    disk.available_spare = Some(log.available_spare_percent);
    disk.critical_warning = log.critical_warning;
    disk.smart_available = true;
}

/// Life remaining from a real wear reading. The NVMe spec lets "percentage
/// used" exceed 100, so the result floors at 0.
pub(crate) fn life_remaining_from_wear(wear_percent: u32) -> u32 {
    100u32.saturating_sub(wear_percent)
}

/// Reads a 128-bit little-endian counter's low 64 bits.
fn read_counter(log: &[u8], offset: usize) -> u64 {
    let end = (offset + 8).min(log.len());
    if end <= offset {
        return 0;
    }
    let mut bytes = [0u8; 8];
    bytes[..end - offset].copy_from_slice(&log[offset..end]);
    u64::from_le_bytes(bytes)
}

/// Parse the 512-byte NVMe SMART / Health Information log page.
pub(crate) fn parse_nvme_smart_log(log: &[u8]) -> Result<NvmeSmart, String> {
    if log.len() < 512 {
        return Err(format!(
            "NVMe SMART log must be 512 bytes, got {}.",
            log.len()
        ));
    }
    let critical_warning = log[0] & 0x1f != 0;
    // Composite temperature is in Kelvin; 0 means "not reported".
    let kelvin = u16::from_le_bytes([log[1], log[2]]);
    Ok(NvmeSmart {
        critical_warning,
        temperature_c: (kelvin > 0).then(|| u32::from(kelvin) - 273),
        available_spare_percent: u32::from(log[3]),
        percentage_used: u32::from(log[5]),
        power_cycles: read_counter(log, 112),
        power_on_hours: read_counter(log, 128),
        unsafe_shutdowns: read_counter(log, 144),
        media_errors: read_counter(log, 160),
    })
}

pub(crate) fn parse_health_lines(text: &str) -> Vec<DriveHealth> {
    text.lines().filter_map(parse_health_line).collect()
}

fn parse_health_line(line: &str) -> Option<DriveHealth> {
    let mut parts = line.split('|');
    let device_id = parts.next()?.trim().to_string();
    if device_id.is_empty() {
        return None;
    }
    let model = parts.next()?.trim().to_string();
    let media_type = parts.next()?.trim().to_string();
    let bus_type = parts.next()?.trim().to_string();
    let size_bytes = parts.next()?.trim().parse().ok()?;
    let health = parts.next()?.trim().to_string();
    let wear: Option<u32> = parts.next().and_then(|value| value.trim().parse().ok());
    let temperature: Option<u32> = parts.next().and_then(|value| value.trim().parse().ok());
    let power_on_hours: Option<u64> = parts.next().and_then(|value| value.trim().parse().ok());
    let read_errors: Option<u64> = parts.next().and_then(|value| value.trim().parse().ok());
    let write_errors: Option<u64> = parts.next().and_then(|value| value.trim().parse().ok());
    Some(DriveHealth {
        device_id,
        model,
        media_type,
        bus_type,
        size_bytes,
        health,
        life_remaining: wear.map(life_remaining_from_wear),
        wear,
        temperature,
        power_on_hours,
        read_errors,
        write_errors,
        reliability_available: wear.is_some() || temperature.is_some() || power_on_hours.is_some(),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_parse_with_and_without_counters() {
        let text = "0|WDC WD20EZBX-00AYRA0|HDD|SATA|2000398934016|Healthy|||||\n1|Samsung SSD 980|SSD|NVMe|1000204886016|Healthy|2|41|1234|0|0\n";
        let disks = parse_health_lines(text);
        assert_eq!(disks.len(), 2);
        assert_eq!(disks[0].model, "WDC WD20EZBX-00AYRA0");
        assert!(!disks[0].reliability_available);
        assert_eq!(disks[0].wear, None);
        assert_eq!(disks[0].life_remaining, None);
        assert_eq!(disks[1].wear, Some(2));
        assert_eq!(disks[1].life_remaining, Some(98));
        assert_eq!(disks[1].temperature, Some(41));
        assert_eq!(disks[1].power_on_hours, Some(1234));
        assert!(disks[1].reliability_available);
    }

    #[test]
    fn short_lines_are_skipped() {
        assert!(parse_health_lines("garbage\n\n").is_empty());
    }

    #[test]
    fn life_remaining_floors_at_zero_past_rated_endurance() {
        assert_eq!(life_remaining_from_wear(0), 100);
        assert_eq!(life_remaining_from_wear(12), 88);
        assert_eq!(life_remaining_from_wear(100), 0);
        assert_eq!(life_remaining_from_wear(140), 0);
    }

    fn sample_smart_log() -> Vec<u8> {
        let mut log = vec![0u8; 512];
        log[0] = 0x04; // reliability degraded flag
        log[1..3].copy_from_slice(&(273u16 + 41).to_le_bytes());
        log[3] = 99;
        log[5] = 12;
        log[48..56].copy_from_slice(&1_000u64.to_le_bytes());
        log[112..120].copy_from_slice(&321u64.to_le_bytes());
        log[128..136].copy_from_slice(&12_428u64.to_le_bytes());
        log[144..152].copy_from_slice(&7u64.to_le_bytes());
        log[160..168].copy_from_slice(&2u64.to_le_bytes());
        log
    }

    #[test]
    fn nvme_log_page_parses_offsets_and_kelvin() {
        let log = parse_nvme_smart_log(&sample_smart_log()).expect("valid log");
        assert!(log.critical_warning);
        assert_eq!(log.temperature_c, Some(41));
        assert_eq!(log.available_spare_percent, 99);
        assert_eq!(log.percentage_used, 12);
        assert_eq!(log.power_cycles, 321);
        assert_eq!(log.power_on_hours, 12_428);
        assert_eq!(log.unsafe_shutdowns, 7);
        assert_eq!(log.media_errors, 2);
    }

    #[test]
    fn zero_kelvin_is_not_a_temperature() {
        let log = parse_nvme_smart_log(&vec![0u8; 512]).expect("valid log");
        assert_eq!(log.temperature_c, None);
        assert!(!log.critical_warning);
        assert_eq!(log.percentage_used, 0);
    }

    #[test]
    fn short_log_is_an_error() {
        assert!(parse_nvme_smart_log(&[0u8; 100]).is_err());
    }

    #[test]
    fn smart_wins_over_windows_wear() {
        let mut disk = DriveHealth {
            device_id: "1".to_string(),
            wear: Some(0),
            temperature: Some(40),
            reliability_available: true,
            ..Default::default()
        };
        let log = parse_nvme_smart_log(&sample_smart_log()).expect("valid log");
        apply_smart(&mut disk, &log);
        assert_eq!(disk.wear, Some(12));
        assert_eq!(disk.life_remaining, Some(88));
        assert_eq!(disk.temperature, Some(41));
        assert_eq!(disk.power_on_hours, Some(12_428));
        assert!(disk.smart_available);
        assert!(disk.critical_warning);
    }

    #[test]
    fn smart_keeps_windows_temperature_when_log_omits_it() {
        let mut disk = DriveHealth {
            device_id: "1".to_string(),
            temperature: Some(40),
            ..Default::default()
        };
        let log = parse_nvme_smart_log(&vec![0u8; 512]).expect("valid log");
        apply_smart(&mut disk, &log);
        assert_eq!(disk.temperature, Some(40));
        assert_eq!(disk.wear, Some(0));
        assert_eq!(disk.life_remaining, Some(100));
    }
}
