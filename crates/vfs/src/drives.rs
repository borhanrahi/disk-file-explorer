use dfe_core::{DriveInfo, DriveKind};

#[cfg(windows)]
pub fn list_drives() -> Vec<DriveInfo> {
    use windows::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    };
    use windows::core::PCWSTR;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();

    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let mount = format!("{letter}:\\");
        let root = wide(&mount);

        let drive_type = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
        let kind = match drive_type {
            2 => DriveKind::Removable,
            3 => DriveKind::Fixed,
            4 => DriveKind::Network,
            5 => DriveKind::Optical,
            6 => DriveKind::Ram,
            _ => DriveKind::Unknown,
        };

        let mut available = 0u64;
        let mut total = 0u64;
        let mut free = 0u64;
        unsafe {
            let _ = GetDiskFreeSpaceExW(
                PCWSTR(root.as_ptr()),
                Some(&mut available),
                Some(&mut total),
                Some(&mut free),
            );
        }

        let mut label_buf = [0u16; 261];
        let mut fs_buf = [0u16; 261];
        let mut serial = 0u32;
        let mut max_component = 0u32;
        let mut flags = 0u32;
        let ok = unsafe {
            GetVolumeInformationW(
                PCWSTR(root.as_ptr()),
                Some(&mut label_buf),
                Some(&mut serial),
                Some(&mut max_component),
                Some(&mut flags),
                Some(&mut fs_buf),
            )
        }
        .is_ok();

        let read_str = |buf: &[u16]| -> Option<String> {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            let s = String::from_utf16_lossy(&buf[..end]);
            (!s.is_empty()).then_some(s)
        };

        let (label, file_system) = if ok {
            (read_str(&label_buf), read_str(&fs_buf))
        } else {
            (None, None)
        };

        drives.push(DriveInfo {
            name: format!("{letter}:"),
            mount_point: mount,
            label,
            file_system,
            kind,
            total_bytes: total,
            free_bytes: free,
            available_bytes: available,
        });
    }

    drives
}

#[cfg(not(windows))]
pub fn list_drives() -> Vec<DriveInfo> {
    vec![DriveInfo {
        name: "/".into(),
        mount_point: "/".into(),
        label: None,
        file_system: None,
        kind: DriveKind::Fixed,
        total_bytes: 0,
        free_bytes: 0,
        available_bytes: 0,
    }]
}
