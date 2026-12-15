//! Physical-disk health: Windows' own verdict plus SMART counters.
//!
//! `Get-PhysicalDisk` answers unelevated (model, media type, size, health
//! verdict). `Get-StorageReliabilityCounter` needs administrator rights for
//! wear, temperature, power-on hours and error counts, so it is wrapped in its
//! own try/catch: without rights the counters stay `None` instead of failing
//! the whole query. A number is never invented.

#[derive(Clone, Debug, Default)]
pub struct DriveHealth {
    pub device_id: String,
    pub model: String,
    pub media_type: String,
    pub bus_type: String,
    pub size_bytes: u64,
    pub health: String,
    pub wear: Option<u32>,
    pub temperature: Option<u32>,
    pub power_on_hours: Option<u64>,
    pub read_errors: Option<u64>,
    pub write_errors: Option<u64>,
    /// True when the SMART counters came back (needs administrator rights).
    pub reliability_available: bool,
}

#[cfg(windows)]
pub fn drive_health() -> Vec<DriveHealth> {
    const SCRIPT: &str = r#"Get-PhysicalDisk | ForEach-Object { $d = $_; $rc = $null; try { $rc = $d | Get-StorageReliabilityCounter -ErrorAction Stop } catch {}; $wear = ''; $temp = ''; $hours = ''; $reads = ''; $writes = ''; if ($rc) { $wear = $rc.Wear; $temp = $rc.Temperature; $hours = $rc.PowerOnHours; $reads = $rc.ReadErrorsUncorrected; $writes = $rc.WriteErrorsUncorrected }; [string]::Join('|', @($d.DeviceId, $d.FriendlyName, $d.MediaType, $d.BusType, $d.Size, $d.HealthStatus, $wear, $temp, $hours, $reads, $writes)) }"#;
    let Ok(output) = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .output()
    else {
        return Vec::new();
    };
    parse_health_lines(&String::from_utf8_lossy(&output.stdout))
}

#[cfg(not(windows))]
pub fn drive_health() -> Vec<DriveHealth> {
    Vec::new()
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
        wear,
        temperature,
        power_on_hours,
        read_errors,
        write_errors,
        reliability_available: wear.is_some()
            || temperature.is_some()
            || power_on_hours.is_some(),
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
        assert_eq!(disks[1].wear, Some(2));
        assert_eq!(disks[1].temperature, Some(41));
        assert_eq!(disks[1].power_on_hours, Some(1234));
        assert!(disks[1].reliability_available);
    }

    #[test]
    fn short_lines_are_skipped() {
        assert!(parse_health_lines("garbage\n\n").is_empty());
    }
}
