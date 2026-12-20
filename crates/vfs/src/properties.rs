//! Everything the tabbed Properties sheet shows, gathered from the OS.
//!
//! The sheet asks for one [`PropertiesData`] when it opens and one
//! [`Hashes`] when the Hashes tab is first shown; both are slow enough to run
//! on a background thread. Each section degrades to an empty value rather
//! than an error: a folder with no ACL to read still shows its General tab.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// The whole sheet for one file or folder.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PropertiesData {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub general: General,
    /// Only .lnk files have a Shortcut tab.
    pub shortcut: Option<Shortcut>,
    pub compatibility: Compatibility,
    pub security: Security,
    /// Label/value rows for the Details tab, in display order.
    pub details: Vec<(String, String)>,
    pub sharing: Vec<Share>,
    /// Only folders have a Customize tab.
    pub customize: Option<Customize>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct General {
    pub type_label: String,
    pub location: String,
    pub size: u64,
    pub size_on_disk: u64,
    pub created_ms: Option<u64>,
    pub modified_ms: Option<u64>,
    pub accessed_ms: Option<u64>,
    pub attributes: Vec<String>,
    pub owner: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Shortcut {
    pub target: String,
    pub target_type: String,
    pub start_in: String,
    pub arguments: String,
    pub run: String,
    pub comment: String,
    pub icon: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Compatibility {
    /// The raw AppCompatFlags value, e.g. `~ RUNASADMIN WIN7RTM`.
    pub raw: String,
    /// The raw tokens as readable labels.
    pub flags: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Security {
    pub owner: String,
    pub group: String,
    pub entries: Vec<Permission>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Permission {
    pub identity: String,
    pub access: String,
    pub allow: bool,
    pub inherited: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Signature {
    /// Valid, NotSigned, HashMismatch, UnknownError...
    pub status: String,
    pub message: String,
    pub signer: String,
    pub issuer: String,
    pub expires: String,
    pub timestamp: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Share {
    pub name: String,
    pub path: String,
    pub remark: String,
    pub current_uses: u32,
    /// Share-level permissions from the share's security descriptor.
    pub permissions: Vec<Permission>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Customize {
    /// The Explorer folder template, e.g. "Pictures".
    pub folder_type: String,
    pub icon: String,
    pub localized_name: String,
    pub info_tip: String,
    pub has_desktop_ini: bool,
}

/// The four hashes the Hashes tab shows, lower-case hex.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hashes {
    pub md5: String,
    pub sha1: String,
    pub sha256: String,
    pub sha512: String,
}

/// Gather every section for `path`. Runs on a background thread.
pub fn gather(path: &Path) -> PropertiesData {
    let mut data = PropertiesData {
        path: path.to_string_lossy().to_string(),
        name: path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string_lossy().to_string()),
        is_dir: path.is_dir(),
        ..Default::default()
    };
    data.general = platform::general(path);
    if !data.is_dir
        && path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
    {
        data.shortcut = platform::shortcut(path);
    }
    data.compatibility = platform::compatibility(path);
    data.security = platform::security(path);
    data.details = platform::details(path);
    data.sharing = platform::sharing(path);
    if data.is_dir {
        data.customize = Some(platform::customize(path));
    }
    data
}

/// Hash a file, reporting bytes read and honouring the cancel flag.
pub fn hash_file(
    path: &Path,
    cancel: &std::sync::atomic::AtomicBool,
    progress: &std::sync::atomic::AtomicU64,
) -> Result<Hashes, String> {
    use std::io::Read;
    use std::sync::atomic::Ordering;

    // digest 0.10 covers md-5 and sha2; sha1 0.11 has its own trait.
    use sha1::Digest as _;
    use sha2::Digest as _;

    let mut file = std::fs::File::open(path)
        .map_err(|error| format!("Could not open {}: {error}", path.display()))?;
    let mut md5 = md5::Md5::new();
    let mut sha1 = sha1::Sha1::new();
    let mut sha256 = sha2::Sha256::new();
    let mut sha512 = sha2::Sha512::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Hash cancelled".to_string());
        }
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        md5.update(&buffer[..read]);
        sha1.update(&buffer[..read]);
        sha256.update(&buffer[..read]);
        sha512.update(&buffer[..read]);
        progress.fetch_add(read as u64, Ordering::Relaxed);
    }
    Ok(Hashes {
        md5: hex::encode(md5.finalize()),
        sha1: hex::encode(sha1.finalize()),
        sha256: hex::encode(sha256.finalize()),
        sha512: hex::encode(sha512.finalize()),
    })
}

/// Unix milliseconds from a system time.
pub fn system_time_ms(time: std::io::Result<std::time::SystemTime>) -> Option<u64> {
    time.ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as u64)
}

#[cfg(windows)]
mod platform {
    use super::*;

    pub(super) fn general(path: &Path) -> General {
        let mut general = General::default();
        if let Ok(md) = std::fs::metadata(path) {
            general.size = if md.is_dir() { 0 } else { md.len() };
            general.size_on_disk = compressed_size(path).unwrap_or(general.size);
            general.created_ms = system_time_ms(md.created());
            general.modified_ms = system_time_ms(md.modified());
            general.accessed_ms = system_time_ms(md.accessed());
        }
        general.type_label = type_label(path);
        general.location = path
            .parent()
            .map(|parent| parent.to_string_lossy().to_string())
            .unwrap_or_default();
        general.attributes = attributes(path);
        general.owner = owner_name(path);
        general
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn wide_path(path: &Path) -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    use std::os::windows::ffi::OsStrExt;

    fn from_wide(buffer: &[u16]) -> String {
        let len = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..len])
    }

    /// Explorer's own type name for the path ("Text Document", "File folder").
    pub(super) fn type_label(path: &Path) -> String {
        use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
        use windows::Win32::UI::Shell::{SHFILEINFOW, SHGFI_TYPENAME, SHGetFileInfoW};
        use windows::core::PCWSTR;

        let wide = wide_path(path);
        let mut info = SHFILEINFOW::default();
        let ok = unsafe {
            SHGetFileInfoW(
                PCWSTR(wide.as_ptr()),
                FILE_ATTRIBUTE_NORMAL,
                Some(&mut info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_TYPENAME,
            )
        };
        if ok == 0 {
            if path.is_dir() {
                "File folder".to_string()
            } else {
                path.extension()
                    .map(|extension| format!("{}-file", extension.to_string_lossy().to_uppercase()))
                    .unwrap_or_else(|| "File".to_string())
            }
        } else {
            from_wide(&info.szTypeName)
        }
    }

    fn compressed_size(path: &Path) -> Option<u64> {
        use windows::Win32::Storage::FileSystem::GetCompressedFileSizeW;
        use windows::core::PCWSTR;

        let wide = wide_path(path);
        let mut high = 0u32;
        let low = unsafe { GetCompressedFileSizeW(PCWSTR(wide.as_ptr()), Some(&mut high)) };
        if low == u32::MAX {
            return None;
        }
        Some(((high as u64) << 32) | low as u64)
    }

    fn attributes(path: &Path) -> Vec<String> {
        use windows::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_DIRECTORY,
            FILE_ATTRIBUTE_ENCRYPTED, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NOT_CONTENT_INDEXED,
            FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_PINNED, FILE_ATTRIBUTE_READONLY,
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SPARSE_FILE, FILE_ATTRIBUTE_SYSTEM,
            FILE_ATTRIBUTE_TEMPORARY, FILE_ATTRIBUTE_UNPINNED, GetFileAttributesW,
        };
        use windows::core::PCWSTR;

        let wide = wide_path(path);
        let value = unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) };
        if value == u32::MAX {
            return Vec::new();
        }
        let mut labels = Vec::new();
        for (flag, label) in [
            (FILE_ATTRIBUTE_READONLY, "Read-only"),
            (FILE_ATTRIBUTE_HIDDEN, "Hidden"),
            (FILE_ATTRIBUTE_SYSTEM, "System"),
            (FILE_ATTRIBUTE_DIRECTORY, "Directory"),
            (FILE_ATTRIBUTE_ARCHIVE, "Archive"),
            (FILE_ATTRIBUTE_COMPRESSED, "Compressed"),
            (FILE_ATTRIBUTE_ENCRYPTED, "Encrypted"),
            (FILE_ATTRIBUTE_NOT_CONTENT_INDEXED, "Not content indexed"),
            (FILE_ATTRIBUTE_OFFLINE, "Offline"),
            (FILE_ATTRIBUTE_PINNED, "Pinned"),
            (FILE_ATTRIBUTE_UNPINNED, "Unpinned"),
            (FILE_ATTRIBUTE_REPARSE_POINT, "Reparse point"),
            (FILE_ATTRIBUTE_SPARSE_FILE, "Sparse file"),
            (FILE_ATTRIBUTE_TEMPORARY, "Temporary"),
        ] {
            if value & flag.0 != 0 {
                labels.push(label.to_string());
            }
        }
        labels
    }

    fn owner_name(path: &Path) -> String {
        let security = security(path);
        security.owner
    }

    pub(super) fn details(path: &Path) -> Vec<(String, String)> {
        let mut rows = Vec::new();
        rows.push(("Type".to_string(), type_label(path)));
        for (label, value) in version_strings(path) {
            rows.push((label.to_string(), value));
        }
        if let Some((width, height)) = image_size(path) {
            rows.push(("Dimensions".to_string(), format!("{width} × {height}")));
        }
        rows
    }

    fn image_size(path: &Path) -> Option<(u32, u32)> {
        let extension = path.extension()?.to_string_lossy().to_lowercase();
        if !matches!(
            extension.as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "ico" | "avif"
        ) {
            return None;
        }
        image::image_dimensions(path).ok()
    }

    fn version_strings(path: &Path) -> Vec<(String, String)> {
        use std::ptr::null_mut;
        use windows::Win32::Storage::FileSystem::{
            GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
        };
        use windows::core::{PCWSTR, w};

        let wide_file = wide_path(path);
        let mut ignored = 0u32;
        let size =
            unsafe { GetFileVersionInfoSizeW(PCWSTR(wide_file.as_ptr()), Some(&mut ignored)) };
        if size == 0 {
            return Vec::new();
        }
        let mut block = vec![0u8; size as usize];
        let ok = unsafe {
            GetFileVersionInfoW(
                PCWSTR(wide_file.as_ptr()),
                None,
                size,
                block.as_mut_ptr() as *mut core::ffi::c_void,
            )
        };
        if ok.is_err() {
            return Vec::new();
        }
        let mut rows = Vec::new();
        let mut buffer = null_mut();
        let mut length = 0u32;
        let ok = unsafe {
            VerQueryValueW(
                block.as_ptr() as *const core::ffi::c_void,
                w!("\\"),
                &mut buffer,
                &mut length,
            )
        };
        if ok.as_bool() && !buffer.is_null() {
            let fixed = unsafe { &*(buffer as *const VS_FIXEDFILEINFO) };
            let file = format!(
                "{}.{}.{}.{}",
                fixed.dwFileVersionMS >> 16,
                fixed.dwFileVersionMS & 0xffff,
                fixed.dwFileVersionLS >> 16,
                fixed.dwFileVersionLS & 0xffff
            );
            let product = format!(
                "{}.{}.{}.{}",
                fixed.dwProductVersionMS >> 16,
                fixed.dwProductVersionMS & 0xffff,
                fixed.dwProductVersionLS >> 16,
                fixed.dwProductVersionLS & 0xffff
            );
            rows.push(("File version".to_string(), file));
            rows.push(("Product version".to_string(), product));
        }
        // The first translation pair names the string table.
        let mut language = 0x0409u16;
        let mut codepage = 0x04b0u16;
        let ok = unsafe {
            VerQueryValueW(
                block.as_ptr() as *const core::ffi::c_void,
                w!("\\VarFileInfo\\Translation"),
                &mut buffer,
                &mut length,
            )
        };
        if ok.as_bool() && !buffer.is_null() && length >= 4 {
            let pair = unsafe { std::slice::from_raw_parts(buffer as *const u16, 2) };
            language = pair[0];
            codepage = pair[1];
        }
        for key in [
            "FileDescription",
            "ProductName",
            "CompanyName",
            "LegalCopyright",
            "OriginalFilename",
            "InternalName",
            "Comments",
        ] {
            let sub = format!("\\StringFileInfo\\{language:04x}{codepage:04x}\\{key}");
            let sub = wide(&sub);
            let ok = unsafe {
                VerQueryValueW(
                    block.as_ptr() as *const core::ffi::c_void,
                    PCWSTR(sub.as_ptr()),
                    &mut buffer,
                    &mut length,
                )
            };
            if ok.as_bool() && !buffer.is_null() && length > 0 {
                let text = from_wide(unsafe {
                    std::slice::from_raw_parts(buffer as *const u16, length as usize)
                });
                if !text.trim().is_empty() {
                    let label = match key {
                        "FileDescription" => "Description",
                        "ProductName" => "Product name",
                        "CompanyName" => "Company",
                        "LegalCopyright" => "Copyright",
                        "OriginalFilename" => "Original name",
                        "InternalName" => "Internal name",
                        "Comments" => "Comments",
                        other => other,
                    };
                    rows.push((label.to_string(), text));
                }
            }
        }
        rows
    }

    // ---------------------------------------------------------------- shortcut

    pub(super) fn shortcut(path: &Path) -> Option<Shortcut> {
        use windows::Win32::System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize, IPersistFile, STGM_READ,
        };
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        use windows::core::{HSTRING, Interface};

        let mut shortcut = Shortcut::default();
        unsafe {
            let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let result = (|| -> Option<()> {
                let link: IShellLinkW =
                    CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
                let persist = link.cast::<IPersistFile>().ok()?;
                let path_wide = wide_path(path);
                let file = HSTRING::from_wide(&path_wide[..path_wide.len() - 1]);
                persist.Load(&file, STGM_READ).ok()?;
                let mut buffer = [0u16; 32768];
                if link.GetPath(&mut buffer, std::ptr::null_mut(), 0).is_ok() {
                    shortcut.target = from_wide(&buffer);
                }
                if link.GetArguments(&mut buffer).is_ok() {
                    shortcut.arguments = from_wide(&buffer);
                }
                if link.GetWorkingDirectory(&mut buffer).is_ok() {
                    shortcut.start_in = from_wide(&buffer);
                }
                if link.GetDescription(&mut buffer).is_ok() {
                    shortcut.comment = from_wide(&buffer);
                }
                let mut icon_index = 0i32;
                if link.GetIconLocation(&mut buffer, &mut icon_index).is_ok() {
                    let icon = from_wide(&buffer);
                    shortcut.icon = if icon.is_empty() {
                        String::new()
                    } else {
                        format!("{icon}, {icon_index}")
                    };
                }
                let show = link.GetShowCmd().unwrap_or_default();
                shortcut.run = match show.0 {
                    3 => "Maximized",
                    7 => "Minimized",
                    _ => "Normal window",
                }
                .to_string();
                Some(())
            })();
            if initialized {
                CoUninitialize();
            }
            result?;
        }
        if !shortcut.target.is_empty() {
            shortcut.target_type = Path::new(&shortcut.target)
                .extension()
                .map(|extension| extension.to_string_lossy().to_uppercase())
                .unwrap_or_else(|| "File".to_string());
        }
        Some(shortcut)
    }

    // ---------------------------------------------------------- compatibility

    const LAYERS: &str = r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";

    pub(super) fn compatibility(path: &Path) -> Compatibility {
        let raw = read_layer(path).unwrap_or_default();
        let flags = raw
            .split_whitespace()
            .filter(|token| *token != "~")
            .map(compat_label)
            .collect();
        Compatibility { raw, flags }
    }

    fn read_layer(path: &Path) -> Option<String> {
        use winreg::RegKey;
        use winreg::enums::HKEY_CURRENT_USER;

        let name = path.to_string_lossy().to_string();
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(LAYERS)
            .ok()?
            .get_value::<String, _>(&name)
            .ok()
    }

    pub(super) fn set_compatibility(path: &Path, raw: Option<&str>) -> Result<(), String> {
        use winreg::RegKey;
        use winreg::enums::{HKEY_CURRENT_USER, KEY_ALL_ACCESS};

        let name = path.to_string_lossy().to_string();
        let root = RegKey::predef(HKEY_CURRENT_USER);
        match raw.map(str::trim).filter(|value| !value.is_empty()) {
            Some(value) => {
                let (key, _) = root
                    .create_subkey(LAYERS)
                    .map_err(|error| error.to_string())?;
                key.set_value(&name, &value.to_string())
                    .map_err(|error| error.to_string())
            }
            None => {
                if let Ok(key) = root.open_subkey_with_flags(LAYERS, KEY_ALL_ACCESS) {
                    let _ = key.delete_value(&name);
                }
                Ok(())
            }
        }
    }

    fn compat_label(token: &str) -> String {
        let upper = token.to_uppercase();
        let label = match upper.as_str() {
            "RUNASADMIN" => "Run as administrator",
            "HIGHDPIAWARE" => "High DPI scaling: application",
            "DPIUNAWARE" => "High DPI scaling: system",
            "GDIDPISCALING" => "High DPI scaling: system (enhanced)",
            "DISABLEDXMAXIMIZEDWINDOWEDMODE" => "Disable fullscreen optimizations",
            "DISABLETHEMES" => "Disable visual themes",
            "256COLOR" => "256 colours",
            "8BITCOLOR" => "8-bit colour",
            "640X480" => "640 x 480 resolution",
            "WIN7RTM" => "Windows 7 compatibility mode",
            "WIN8RTM" => "Windows 8 compatibility mode",
            "WIN81RTM" => "Windows 8.1 compatibility mode",
            "WIN10RTM" => "Windows 10 compatibility mode",
            "WINVISTARTM" => "Windows Vista compatibility mode",
            "WINXPSP3" | "WINXPSP2" => "Windows XP compatibility mode",
            "NOCRASHBOX" => "Disable crash prompt",
            "ELEVATE" => "Always ask for elevation",
            other => other,
        };
        label.to_string()
    }

    // --------------------------------------------------------------- security

    pub(super) fn security(path: &Path) -> Security {
        use windows::Win32::Foundation::LocalFree;
        use windows::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
        use windows::Win32::Security::{
            ACL, DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
            PSECURITY_DESCRIPTOR, PSID,
        };
        use windows::core::PCWSTR;

        let wide = wide_path(path);
        let mut owner = PSID::default();
        let mut group = PSID::default();
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        let info = unsafe {
            GetNamedSecurityInfoW(
                PCWSTR(wide.as_ptr()),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                Some(&mut owner),
                Some(&mut group),
                Some(&mut dacl),
                None,
                &mut descriptor,
            )
        };
        let mut security = Security::default();
        if info != windows::Win32::Foundation::ERROR_SUCCESS {
            return security;
        }
        security.owner = sid_name(owner);
        security.group = sid_name(group);
        if !dacl.is_null() {
            security.entries = dacl_entries(dacl);
        }
        unsafe {
            let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(descriptor.0)));
        }
        security
    }

    /// Allow/deny entries of one DACL, as the sheet shows them.
    fn dacl_entries(dacl: *mut windows::Win32::Security::ACL) -> Vec<Permission> {
        use windows::Win32::Security::{
            ACL_SIZE_INFORMATION, AclSizeInformation, GetAce, GetAclInformation, PSID,
        };

        let mut entries = Vec::new();
        let mut sizes = ACL_SIZE_INFORMATION::default();
        let ok = unsafe {
            GetAclInformation(
                dacl,
                &mut sizes as *mut _ as *mut core::ffi::c_void,
                std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            )
        };
        if ok.is_err() {
            return entries;
        }
        for index in 0..sizes.AceCount {
            let mut ace: *mut core::ffi::c_void = std::ptr::null_mut();
            if unsafe { GetAce(dacl, index, &mut ace) }.is_err() || ace.is_null() {
                continue;
            }
            let header = unsafe { &*(ace as *const windows::Win32::Security::ACE_HEADER) };
            let inherited = header.AceFlags & windows::Win32::Security::INHERITED_ACE.0 as u8 != 0;
            let mask = unsafe { *((ace as *const u8).add(4) as *const u32) };
            let allow = match header.AceType {
                0 | 0x9 | 0xb => Some(true),
                1 | 0xa | 0xc => Some(false),
                _ => None,
            };
            let Some(allow) = allow else {
                continue;
            };
            let identity = if matches!(header.AceType, 0 | 1) {
                let sid = unsafe { PSID((ace as *const u8).add(8) as *mut core::ffi::c_void) };
                sid_name(sid)
            } else {
                // Callback/object ACEs carry extra fields before the SID.
                "Object ACE".to_string()
            };
            entries.push(Permission {
                identity,
                access: access_summary(mask),
                allow,
                inherited,
            });
        }
        entries
    }

    fn sid_name(sid: windows::Win32::Security::PSID) -> String {
        use windows::Win32::Security::{LookupAccountSidW, SID_NAME_USE};
        use windows::core::PWSTR;

        if sid.is_invalid() {
            return String::new();
        }
        let mut name = [0u16; 256];
        let mut domain = [0u16; 256];
        let mut name_len = name.len() as u32;
        let mut domain_len = domain.len() as u32;
        let mut kind = SID_NAME_USE::default();
        let ok = unsafe {
            LookupAccountSidW(
                None,
                sid,
                Some(PWSTR(name.as_mut_ptr())),
                &mut name_len,
                Some(PWSTR(domain.as_mut_ptr())),
                &mut domain_len,
                &mut kind,
            )
        };
        if ok.is_err() {
            return "Unknown account".to_string();
        }
        let name = from_wide(&name);
        let domain = from_wide(&domain);
        if domain.is_empty() {
            name
        } else {
            format!("{domain}\\{name}")
        }
    }

    /// A Windows-style summary of one access mask.
    fn access_summary(mask: u32) -> String {
        match mask {
            0x1f01ff => "Full control".to_string(),
            0x1301bf => "Modify".to_string(),
            0x1200a9 => "Read & execute".to_string(),
            0x120089 => "Read".to_string(),
            0x120116 => "Write".to_string(),
            _ => {
                let mut rights = Vec::new();
                for (bit, label) in [
                    (0x0001u32, "Read data"),
                    (0x0002, "Write data"),
                    (0x0004, "Append data"),
                    (0x0010, "Create folders"),
                    (0x0020, "Execute"),
                    (0x0040, "Delete child"),
                    (0x0080, "Read attributes"),
                    (0x0100, "Write attributes"),
                    (0x010000, "Delete"),
                    (0x020000, "Change permissions"),
                    (0x040000, "Take ownership"),
                    (0x080000, "Synchronize"),
                ] {
                    if mask & bit != 0 {
                        rights.push(label);
                    }
                }
                if rights.is_empty() {
                    format!("Special ({mask:#010x})")
                } else {
                    rights.join(", ")
                }
            }
        }
    }

    // ------------------------------------------------------------- signatures

    pub(super) fn signatures(path: &Path) -> Vec<Signature> {
        let quoted = path.to_string_lossy().replace('\'', "''");
        let script = format!(
            "$sig = Get-AuthenticodeSignature -LiteralPath '{quoted}'; \
             $signer = ''; $issuer = ''; $expires = ''; $stamp = ''; \
             if ($sig.SignerCertificate) {{ \
                 $signer = $sig.SignerCertificate.Subject; \
                 $issuer = $sig.SignerCertificate.Issuer; \
                 $expires = $sig.SignerCertificate.NotAfter.ToString('yyyy-MM-dd HH:mm'); \
             }} \
             if ($sig.TimeStamperCertificate) {{ $stamp = $sig.TimeStamperCertificate.Subject }}; \
             [pscustomobject]@{{ Status = [string]$sig.Status; Message = $sig.StatusMessage; \
                 Signer = $signer; Issuer = $issuer; Expires = $expires; Timestamp = $stamp }} \
             | ConvertTo-Json -Compress"
        );
        let Ok(output) = crate::hidden_command("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
        else {
            return Vec::new();
        };
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&output.stdout) else {
            return Vec::new();
        };
        let field = |key: &str| {
            value
                .get(key)
                .and_then(|item| item.as_str())
                .unwrap_or_default()
                .to_string()
        };
        vec![Signature {
            status: field("Status"),
            message: field("Message"),
            signer: field("Signer"),
            issuer: field("Issuer"),
            expires: field("Expires"),
            timestamp: field("Timestamp"),
        }]
    }

    // ---------------------------------------------------------------- sharing

    pub(super) fn sharing(path: &Path) -> Vec<Share> {
        use windows::Win32::NetworkManagement::NetManagement::NetApiBufferFree;
        use windows::Win32::Storage::FileSystem::{NetShareEnum, SHARE_INFO_2};
        use windows::core::PCWSTR;

        // The netapi convention for "any buffer size".
        const MAX_PREFERRED_LENGTH: u32 = u32::MAX;

        let target = path.to_string_lossy().trim_end_matches('\\').to_lowercase();
        let mut buffer: *mut u8 = std::ptr::null_mut();
        let mut entries_read = 0u32;
        let mut total = 0u32;
        let mut resume = 0u32;
        let status = unsafe {
            NetShareEnum(
                PCWSTR::null(),
                2,
                &mut buffer,
                MAX_PREFERRED_LENGTH,
                &mut entries_read,
                &mut total,
                Some(&mut resume),
            )
        };
        if status != 0 || buffer.is_null() {
            return Vec::new();
        }
        let mut shares = Vec::new();
        let rows = unsafe {
            std::slice::from_raw_parts(buffer as *const SHARE_INFO_2, entries_read as usize)
        };
        for row in rows {
            let name = pwstr_to_string(row.shi2_netname);
            if name.ends_with('$') {
                continue;
            }
            let share_path = pwstr_to_string(row.shi2_path)
                .trim_end_matches('\\')
                .to_lowercase();
            if share_path.is_empty() {
                continue;
            }
            if target == share_path || target.starts_with(&format!("{share_path}\\")) {
                let permissions = share_permissions(&name);
                shares.push(Share {
                    name,
                    path: pwstr_to_string(row.shi2_path),
                    remark: pwstr_to_string(row.shi2_remark),
                    current_uses: row.shi2_current_uses,
                    permissions,
                });
            }
        }
        unsafe {
            let _ = NetApiBufferFree(Some(buffer as *const core::ffi::c_void));
        }
        shares
    }

    fn pwstr_to_string(text: windows::core::PWSTR) -> String {
        if text.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        unsafe {
            while *text.0.add(len) != 0 {
                len += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(text.0, len))
        }
    }

    /// Create a network share for `path`, readable by everyone on the LAN.
    /// Needs administrator rights, so the app runs it through its helper.
    pub(super) fn add_share(path: &Path, name: &str) -> Result<(), String> {
        use windows::Win32::Storage::FileSystem::{
            NetShareAdd, SHARE_INFO_2, SHARE_INFO_PERMISSIONS, STYPE_DISKTREE,
        };
        use windows::core::{PCWSTR, PWSTR};

        let mut name_wide = wide(name);
        let mut path_wide = wide_path(path);
        let info = SHARE_INFO_2 {
            shi2_netname: PWSTR(name_wide.as_mut_ptr()),
            shi2_type: STYPE_DISKTREE,
            shi2_remark: PWSTR::null(),
            shi2_permissions: SHARE_INFO_PERMISSIONS(0),
            shi2_max_uses: u32::MAX,
            shi2_current_uses: 0,
            shi2_path: PWSTR(path_wide.as_mut_ptr()),
            shi2_passwd: PWSTR::null(),
        };
        let status =
            unsafe { NetShareAdd(PCWSTR::null(), 2, &info as *const _ as *const u8, None) };
        match status {
            0 => Ok(()),
            2118 => Err(format!("A share named \"{name}\" already exists")),
            other => Err(format!("Could not share the folder (error {other})")),
        }
    }

    /// Stop sharing a folder by share name. Needs administrator rights.
    pub(super) fn remove_share(name: &str) -> Result<(), String> {
        use windows::Win32::Storage::FileSystem::NetShareDel;
        use windows::core::PCWSTR;

        let name_wide = wide(name);
        let status = unsafe { NetShareDel(PCWSTR::null(), PCWSTR(name_wide.as_ptr()), None) };
        if status == 0 {
            Ok(())
        } else {
            Err(format!("Could not stop sharing (error {status})"))
        }
    }

    /// The share-level permissions of one share.
    fn share_permissions(name: &str) -> Vec<Permission> {
        use windows::Win32::NetworkManagement::NetManagement::NetApiBufferFree;
        use windows::Win32::Security::GetSecurityDescriptorDacl;
        use windows::Win32::Storage::FileSystem::{NetShareGetInfo, SHARE_INFO_502};
        use windows::core::PCWSTR;

        let name_wide = wide(name);
        let mut buffer: *mut u8 = std::ptr::null_mut();
        let status = unsafe {
            NetShareGetInfo(PCWSTR::null(), PCWSTR(name_wide.as_ptr()), 502, &mut buffer)
        };
        if status != 0 || buffer.is_null() {
            return Vec::new();
        }
        let mut entries = Vec::new();
        unsafe {
            let info = &*(buffer as *const SHARE_INFO_502);
            let mut present = windows::core::BOOL(0);
            let mut defaulted = windows::core::BOOL(0);
            let mut dacl = std::ptr::null_mut();
            if GetSecurityDescriptorDacl(
                info.shi502_security_descriptor,
                &mut present,
                &mut dacl,
                &mut defaulted,
            )
            .is_ok()
                && !dacl.is_null()
            {
                entries = dacl_entries(dacl);
            }
            let _ = NetApiBufferFree(Some(buffer as *const core::ffi::c_void));
        }
        entries
    }

    /// Replace a share's permissions with one ACE for Everyone: full control
    /// for read & write, read & execute otherwise. Needs administrator rights.
    pub(super) fn set_share_access(name: &str, writable: bool) -> Result<(), String> {
        use windows::Win32::NetworkManagement::NetManagement::NetApiBufferFree;
        use windows::Win32::Security::{
            ACL, ACL_REVISION, AddAccessAllowedAce, CreateWellKnownSid, InitializeAcl,
            InitializeSecurityDescriptor, PSECURITY_DESCRIPTOR, PSID, SECURITY_DESCRIPTOR,
            SetSecurityDescriptorDacl, WinWorldSid,
        };
        use windows::Win32::Storage::FileSystem::{
            NetShareGetInfo, NetShareSetInfo, SHARE_INFO_502,
        };
        use windows::core::PCWSTR;

        let name_wide = wide(name);
        let mut buffer: *mut u8 = std::ptr::null_mut();
        let status = unsafe {
            NetShareGetInfo(PCWSTR::null(), PCWSTR(name_wide.as_ptr()), 502, &mut buffer)
        };
        if status != 0 || buffer.is_null() {
            return Err(format!("Could not read the share (error {status})"));
        }
        let mut descriptor = SECURITY_DESCRIPTOR::default();
        let mut acl = [0u8; 256];
        let mut sid = [0u8; 64];
        let mask = if writable { 0x1f01ff } else { 0x1200a9 };
        let built = unsafe {
            let acl_ptr = acl.as_mut_ptr() as *mut ACL;
            let mut sid_size = sid.len() as u32;
            // Revision 1 is SECURITY_DESCRIPTOR_REVISION.
            InitializeSecurityDescriptor(
                PSECURITY_DESCRIPTOR(&mut descriptor as *mut _ as *mut core::ffi::c_void),
                1,
            )
            .is_ok()
                && InitializeAcl(acl_ptr, acl.len() as u32, ACL_REVISION).is_ok()
                && CreateWellKnownSid(
                    WinWorldSid,
                    None,
                    Some(PSID(sid.as_mut_ptr() as *mut core::ffi::c_void)),
                    &mut sid_size,
                )
                .is_ok()
                && AddAccessAllowedAce(
                    acl_ptr,
                    ACL_REVISION,
                    mask,
                    PSID(sid.as_mut_ptr() as *mut core::ffi::c_void),
                )
                .is_ok()
                && SetSecurityDescriptorDacl(
                    PSECURITY_DESCRIPTOR(&mut descriptor as *mut _ as *mut core::ffi::c_void),
                    true,
                    Some(acl_ptr),
                    false,
                )
                .is_ok()
        };
        if !built {
            unsafe {
                let _ = NetApiBufferFree(Some(buffer as *const core::ffi::c_void));
            }
            return Err("Could not build the share permissions".to_string());
        }
        let result = unsafe {
            let mut info = *(buffer as *const SHARE_INFO_502);
            info.shi502_security_descriptor =
                PSECURITY_DESCRIPTOR(&mut descriptor as *mut _ as *mut core::ffi::c_void);
            let status = NetShareSetInfo(
                PCWSTR::null(),
                PCWSTR(name_wide.as_ptr()),
                502,
                &info as *const _ as *const u8,
                None,
            );
            let _ = NetApiBufferFree(Some(buffer as *const core::ffi::c_void));
            status
        };
        if result == 0 {
            Ok(())
        } else {
            Err(format!(
                "Could not change the share permissions (error {result})"
            ))
        }
    }

    pub(super) fn open_sharing_properties(path: &Path) -> bool {
        use windows::Win32::UI::Shell::{SHOP_FILEPATH, SHObjectProperties};
        use windows::core::PCWSTR;

        let wide = wide_path(path);
        unsafe {
            SHObjectProperties(
                None,
                SHOP_FILEPATH,
                PCWSTR(wide.as_ptr()),
                windows::core::w!("Sharing"),
            )
            .as_bool()
        }
    }

    // -------------------------------------------------------------- customize

    pub(super) fn customize(path: &Path) -> Customize {
        let ini = path.join("desktop.ini");
        let mut customize = Customize {
            has_desktop_ini: ini.is_file(),
            folder_type: ini_value(&ini, "ViewState", "FolderType").unwrap_or_default(),
            icon: ini_value(&ini, ".ShellClassInfo", "IconResource").unwrap_or_default(),
            localized_name: ini_value(&ini, ".ShellClassInfo", "LocalizedResourceName")
                .unwrap_or_default(),
            info_tip: ini_value(&ini, ".ShellClassInfo", "InfoTip").unwrap_or_default(),
        };
        customize.folder_type = folder_type_name(&customize.folder_type);
        customize
    }

    fn folder_type_name(value: &str) -> String {
        let upper = value.trim().to_uppercase();
        let label = match upper.as_str() {
            "" => "",
            "GENERIC" | "{5C4F28B5-F869-4E84-8E60-F11DB97C5CC7}" => "General items",
            "DOCUMENTS" | "{7D49D726-3C21-4F05-99AA-FDC2C9474656}" => "Documents",
            "PICTURES" | "{B3690E58-E961-423B-B687-386EBFD83239}" => "Pictures",
            "MUSIC" | "{94D6DDCC-4A68-4175-A374-BD584A510B78}" => "Music",
            "VIDEOS" | "{5FA96407-7E77-483C-AC93-691D05850DE8}" => "Videos",
            other => return other.to_string(),
        };
        label.to_string()
    }

    fn read_text(path: &Path) -> Option<String> {
        let bytes = std::fs::read(path).ok()?;
        if bytes.starts_with(&[0xff, 0xfe]) {
            let units: Vec<u16> = bytes[2..]
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            Some(String::from_utf16_lossy(&units))
        } else {
            Some(String::from_utf8_lossy(&bytes).to_string())
        }
    }

    fn ini_value(path: &Path, section: &str, key: &str) -> Option<String> {
        let text = read_text(path)?;
        let mut current = String::new();
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') && line.ends_with(']') {
                current = line[1..line.len() - 1].to_string();
            } else if let Some((left, right)) = line.split_once('=') {
                if current.eq_ignore_ascii_case(section) && left.trim().eq_ignore_ascii_case(key) {
                    return Some(right.trim().to_string());
                }
            }
        }
        None
    }

    /// Set `[ViewState] FolderType` in the folder's desktop.ini, creating it
    /// when needed, and mark both files the way Explorer does.
    pub(super) fn set_folder_type(path: &Path, folder_type: &str) -> Result<(), String> {
        let ini = path.join("desktop.ini");
        let mut sections: Vec<(String, Vec<(String, String)>)> = read_text(&ini)
            .map(|text| parse_ini(&text))
            .unwrap_or_default();
        set_ini(&mut sections, "ViewState", "FolderType", folder_type);
        set_ini(&mut sections, "ViewState", "Mode", "");
        set_ini(&mut sections, "ViewState", "Vid", "");
        let text = write_ini(&sections);
        std::fs::write(&ini, text)
            .map_err(|error| format!("Could not write desktop.ini: {error}"))?;
        set_attributes(&ini, 0x2 | 0x4)?; // hidden + system
        set_attributes(path, 0x1)?; // read-only, so Explorer honours it
        Ok(())
    }

    pub(super) fn clear_customization(path: &Path) -> Result<(), String> {
        let ini = path.join("desktop.ini");
        if ini.exists() {
            std::fs::remove_file(&ini)
                .map_err(|error| format!("Could not remove desktop.ini: {error}"))?;
        }
        {
            use windows::Win32::Storage::FileSystem::{
                FILE_ATTRIBUTE_READONLY, GetFileAttributesW, SetFileAttributesW,
            };
            use windows::core::PCWSTR;

            let wide = wide_path(path);
            let attributes = unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) };
            if attributes != u32::MAX && attributes & FILE_ATTRIBUTE_READONLY.0 != 0 {
                let wanted = attributes & !FILE_ATTRIBUTE_READONLY.0;
                unsafe {
                    let _ = SetFileAttributesW(
                        PCWSTR(wide.as_ptr()),
                        windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(wanted),
                    );
                }
            }
        }
        Ok(())
    }

    fn set_attributes(path: &Path, extra: u32) -> Result<(), String> {
        use windows::Win32::Storage::FileSystem::{
            FILE_FLAGS_AND_ATTRIBUTES, GetFileAttributesW, SetFileAttributesW,
        };
        use windows::core::PCWSTR;

        let wide = wide_path(path);
        let attributes = unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) };
        let attributes = if attributes == u32::MAX {
            extra
        } else {
            attributes | extra
        };
        unsafe { SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(attributes)) }
            .map_err(|error| error.to_string())
    }

    fn parse_ini(text: &str) -> Vec<(String, Vec<(String, String)>)> {
        let mut sections: Vec<(String, Vec<(String, String)>)> = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') && line.ends_with(']') {
                sections.push((line[1..line.len() - 1].to_string(), Vec::new()));
            } else if let Some((key, value)) = line.split_once('=') {
                if let Some((_, entries)) = sections.last_mut() {
                    entries.push((key.trim().to_string(), value.trim().to_string()));
                }
            }
        }
        sections
    }

    fn set_ini(
        sections: &mut Vec<(String, Vec<(String, String)>)>,
        section: &str,
        key: &str,
        value: &str,
    ) {
        let index = match sections
            .iter()
            .position(|(name, _)| name.eq_ignore_ascii_case(section))
        {
            Some(index) => index,
            None => {
                sections.push((section.to_string(), Vec::new()));
                sections.len() - 1
            }
        };
        let entries = &mut sections[index].1;
        match entries
            .iter_mut()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
        {
            Some((_, current)) => *current = value.to_string(),
            None => entries.push((key.to_string(), value.to_string())),
        }
    }

    fn write_ini(sections: &[(String, Vec<(String, String)>)]) -> String {
        let mut text = String::new();
        for (section, entries) in sections {
            text.push_str(&format!("[{section}]\r\n"));
            for (key, value) in entries {
                text.push_str(&format!("{key}={value}\r\n"));
            }
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    use super::*;

    #[test]
    fn hashes_match_known_vectors() {
        let path = std::env::temp_dir().join(format!("dfe-hash-{}.txt", std::process::id()));
        std::fs::write(&path, b"abc").expect("temp file");
        let cancel = AtomicBool::new(false);
        let progress = AtomicU64::new(0);
        let hashes = hash_file(&path, &cancel, &progress).expect("hashes");
        let _ = std::fs::remove_file(&path);
        assert_eq!(hashes.md5, "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(hashes.sha1, "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(
            hashes.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(progress.load(Ordering::Relaxed), 3);
    }

    #[cfg(windows)]
    #[test]
    fn gather_reads_a_real_file() {
        let path = std::env::temp_dir().join(format!("dfe-props-{}.txt", std::process::id()));
        std::fs::write(&path, b"hello properties").expect("temp file");
        let data = gather(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(data.general.size, 16);
        assert!(!data.general.type_label.is_empty());
        assert!(!data.security.owner.is_empty());
        assert!(!data.details.is_empty());
        assert!(data.shortcut.is_none());
        assert!(data.customize.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn signatures_read_for_a_file() {
        let path = std::env::temp_dir().join(format!("dfe-sig-{}.txt", std::process::id()));
        std::fs::write(&path, b"unsigned").expect("temp file");
        let signatures = signatures(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(signatures.len(), 1);
        assert!(!signatures[0].status.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn folder_customization_round_trips() {
        let path = std::env::temp_dir().join(format!("dfe-customize-{}", std::process::id()));
        std::fs::create_dir_all(&path).expect("temp folder");
        set_folder_type(&path, "Pictures").expect("set folder type");
        let data = gather(&path);
        assert_eq!(
            data.customize
                .as_ref()
                .map(|item| item.folder_type.as_str()),
            Some("Pictures")
        );
        clear_folder_customization(&path).expect("clear customization");
        let data = gather(&path);
        assert!(
            data.customize
                .as_ref()
                .is_some_and(|item| item.folder_type.is_empty())
        );
        let _ = std::fs::remove_dir_all(&path);
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    pub(super) fn general(path: &Path) -> General {
        let mut general = General::default();
        if let Ok(md) = std::fs::metadata(path) {
            general.size = if md.is_dir() { 0 } else { md.len() };
            general.size_on_disk = general.size;
            general.created_ms = system_time_ms(md.created());
            general.modified_ms = system_time_ms(md.modified());
            general.accessed_ms = system_time_ms(md.accessed());
        }
        general.location = path
            .parent()
            .map(|parent| parent.to_string_lossy().to_string())
            .unwrap_or_default();
        general.type_label = if path.is_dir() {
            "Folder".to_string()
        } else {
            path.extension()
                .map(|extension| extension.to_string_lossy().to_uppercase())
                .unwrap_or_else(|| "File".to_string())
        };
        general
    }

    pub(super) fn shortcut(_path: &Path) -> Option<Shortcut> {
        None
    }

    pub(super) fn compatibility(_path: &Path) -> Compatibility {
        Compatibility::default()
    }

    pub(super) fn security(_path: &Path) -> Security {
        Security::default()
    }

    pub(super) fn details(_path: &Path) -> Vec<(String, String)> {
        Vec::new()
    }

    pub(super) fn signatures(_path: &Path) -> Vec<Signature> {
        Vec::new()
    }

    pub(super) fn sharing(_path: &Path) -> Vec<Share> {
        Vec::new()
    }

    pub(super) fn customize(_path: &Path) -> Customize {
        Customize::default()
    }
}

/// Authenticode status for a file. Backed by PowerShell, so it is slower than
/// [`gather`]; the sheet asks for it only when the Signatures tab is opened.
pub fn signatures(path: &Path) -> Vec<Signature> {
    #[cfg(windows)]
    {
        platform::signatures(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Vec::new()
    }
}

/// Where a shortcut points, when the file is one.
pub fn shortcut_target(path: &Path) -> Option<String> {
    #[cfg(windows)]
    {
        platform::shortcut(path).map(|shortcut| shortcut.target)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

/// Remember (or clear, with `None`) the compatibility flags for `path`.
pub fn set_compatibility(path: &Path, raw: Option<&str>) -> Result<(), String> {
    #[cfg(windows)]
    {
        platform::set_compatibility(path, raw)
    }
    #[cfg(not(windows))]
    {
        let _ = (path, raw);
        Err("Compatibility settings are Windows-only".to_string())
    }
}

/// Open Windows' own Sharing page for the path; the privileged change itself
/// stays with the system dialog.
pub fn open_sharing_properties(path: &Path) -> bool {
    #[cfg(windows)]
    {
        platform::open_sharing_properties(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

/// Create a network share named `name` for `path`. Needs administrator
/// rights; the app runs it in an elevated helper.
pub fn add_share(path: &Path, name: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        platform::add_share(path, name)
    }
    #[cfg(not(windows))]
    {
        let _ = (path, name);
        Err("Network sharing is Windows-only".to_string())
    }
}

/// Stop sharing a folder by share name. Needs administrator rights.
pub fn remove_share(name: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        platform::remove_share(name)
    }
    #[cfg(not(windows))]
    {
        let _ = name;
        Err("Network sharing is Windows-only".to_string())
    }
}

/// Grant read-only (`writable = false`) or read & write access to a share.
/// Needs administrator rights.
pub fn set_share_access(name: &str, writable: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        platform::set_share_access(name, writable)
    }
    #[cfg(not(windows))]
    {
        let _ = (name, writable);
        Err("Network sharing is Windows-only".to_string())
    }
}

/// Optimize a folder for a content type (General items, Documents, Pictures,
/// Music or Videos) by writing its desktop.ini.
pub fn set_folder_type(path: &Path, folder_type: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        platform::set_folder_type(path, folder_type)
    }
    #[cfg(not(windows))]
    {
        let _ = (path, folder_type);
        Err("Folder customization is Windows-only".to_string())
    }
}

/// Remove the folder's desktop.ini and the read-only mark it needs.
pub fn clear_folder_customization(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        platform::clear_customization(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err("Folder customization is Windows-only".to_string())
    }
}
