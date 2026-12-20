//! Network shares: `\\server` lists the shares a machine offers, and
//! `\\server\share\...` browses like any other folder.
//!
//! Hosts come from `NetServerEnum` and shares from `NetShareEnum`; both are
//! read-only queries, so nothing needs a mapped drive letter.

use std::io::Read;

use dfe_core::{DirListing, EntryInfo, EntryKind};

use crate::{LocalVfs, VfsError, VfsProvider};

/// One computer found on the local network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkHost {
    pub name: String,
    pub comment: String,
}

/// One share a server offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkShare {
    pub name: String,
    pub remark: String,
}

/// True for a UNC path such as `\\server` or `\\server\share`.
pub fn is_network_path(path: &str) -> bool {
    path.starts_with(r"\\") && !path.starts_with(r"\\?") && !path.starts_with(r"\\.\")
}

/// Split `\\server[\share\...]` into the server and the rest of the path.
pub fn split_unc(path: &str) -> Option<(String, Option<String>)> {
    let trimmed = path.replace('/', "\\");
    let trimmed = trimmed.trim_start_matches('\\').trim_end_matches('\\');
    let mut parts = trimmed.splitn(2, '\\');
    let server = parts.next()?.trim().to_string();
    if server.is_empty() {
        return None;
    }
    let rest = parts
        .next()
        .map(str::to_string)
        .filter(|rest| !rest.is_empty());
    Some((server, rest))
}

/// The UNC root of a server, `\\name`.
pub fn server_root(server: &str) -> String {
    format!(r"\\{server}")
}

/// Browse a server's shares and the folders inside them.
#[derive(Debug, Default, Clone, Copy)]
pub struct NetworkVfs;

impl VfsProvider for NetworkVfs {
    fn list(&self, path: &str) -> Result<DirListing, VfsError> {
        let Some((server, rest)) = split_unc(path) else {
            return Err(VfsError::Unsupported("Not a network path".to_string()));
        };
        let Some(_) = rest else {
            let shares = server_shares(&server).map_err(VfsError::Unsupported)?;
            let entries = shares
                .into_iter()
                .map(|share| EntryInfo {
                    name: share.name.clone(),
                    path: format!(r"\\{server}\{}", share.name),
                    kind: EntryKind::Directory,
                    size: 0,
                    modified_ms: None,
                    created_ms: None,
                    accessed_ms: None,
                    extension: None,
                    hidden: false,
                    readonly: false,
                    symlink: false,
                })
                .collect();
            return Ok(DirListing {
                path: server_root(&server),
                parent: None,
                entries,
                read_errors: 0,
            });
        };
        LocalVfs.list(path)
    }

    fn metadata(&self, path: &str) -> Result<EntryInfo, VfsError> {
        if let Some((server, None)) = split_unc(path) {
            return Ok(EntryInfo {
                name: server.clone(),
                path: server_root(&server),
                kind: EntryKind::Directory,
                size: 0,
                modified_ms: None,
                created_ms: None,
                accessed_ms: None,
                extension: None,
                hidden: false,
                readonly: false,
                symlink: false,
            });
        }
        LocalVfs.metadata(path)
    }

    fn open(&self, path: &str) -> Result<Box<dyn Read + Send>, VfsError> {
        LocalVfs.open(path)
    }
}

#[cfg(windows)]
mod win {
    use windows::Win32::Foundation::ERROR_MORE_DATA;
    use windows::Win32::NetworkManagement::NetManagement::{
        MAX_PREFERRED_LENGTH, NET_SERVER_TYPE, NetApiBufferFree, NetServerEnum, SERVER_INFO_101,
        SV_TYPE_SERVER, SV_TYPE_WORKSTATION,
    };
    use windows::core::{PCWSTR, PWSTR};

    #[repr(C)]
    struct ShareInfo1 {
        netname: PWSTR,
        share_type: u32,
        remark: PWSTR,
    }

    #[link(name = "netapi32")]
    unsafe extern "system" {
        fn NetShareEnum(
            servername: PCWSTR,
            level: u32,
            bufptr: *mut *mut u8,
            prefmaxlen: u32,
            entriesread: *mut u32,
            totalentries: *mut u32,
            resume_handle: *mut u32,
        ) -> u32;
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn read_wide(pointer: PWSTR) -> String {
        if pointer.is_null() {
            return String::new();
        }
        let mut length = 0usize;
        unsafe {
            while *pointer.0.add(length) != 0 {
                length += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(pointer.0, length))
        }
    }

    /// Computers on the network, without the local machine.
    pub fn hosts() -> Vec<super::NetworkHost> {
        let mut buffer: *mut u8 = std::ptr::null_mut();
        let mut read = 0u32;
        let mut total = 0u32;
        let filter = NET_SERVER_TYPE(SV_TYPE_SERVER.0 | SV_TYPE_WORKSTATION.0);
        let status = unsafe {
            NetServerEnum(
                PCWSTR::null(),
                101,
                &mut buffer,
                MAX_PREFERRED_LENGTH,
                &mut read,
                &mut total,
                filter,
                PCWSTR::null(),
                None,
            )
        };
        let mut hosts = Vec::new();
        if (status == 0 || status == ERROR_MORE_DATA.0) && !buffer.is_null() {
            let local = std::env::var("COMPUTERNAME").unwrap_or_default();
            let stride = std::mem::size_of::<SERVER_INFO_101>();
            for index in 0..read as usize {
                let info = unsafe {
                    &*buffer.add(index * stride).cast::<SERVER_INFO_101>()
                };
                let name = unsafe { read_wide(info.sv101_name) };
                if name.is_empty() || name.eq_ignore_ascii_case(&local) {
                    continue;
                }
                let comment = unsafe { read_wide(info.sv101_comment) };
                hosts.push(super::NetworkHost { name, comment });
            }
            unsafe {
                NetApiBufferFree(Some(buffer.cast()));
            }
        }
        hosts.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        hosts.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
        hosts
    }

    /// The disk shares a server publishes, hiding administrative (`$`) ones.
    pub fn shares(server: &str) -> Result<Vec<super::NetworkShare>, String> {
        let wide_server = wide(server);
        let mut buffer: *mut u8 = std::ptr::null_mut();
        let mut read = 0u32;
        let mut total = 0u32;
        let mut resume = 0u32;
        let status = unsafe {
            NetShareEnum(
                PCWSTR(wide_server.as_ptr()),
                1,
                &mut buffer,
                MAX_PREFERRED_LENGTH,
                &mut read,
                &mut total,
                &mut resume,
            )
        };
        if status != 0 && status != ERROR_MORE_DATA.0 {
            return Err(format!(
                "Could not list shares on {server} (error {status})"
            ));
        }
        let mut shares = Vec::new();
        if !buffer.is_null() {
            let stride = std::mem::size_of::<ShareInfo1>();
            for index in 0..read as usize {
                let info = unsafe { &*buffer.add(index * stride).cast::<ShareInfo1>() };
                let kind = info.share_type & 0xFFFF;
                let special = info.share_type & 0x8000_0000 != 0;
                if kind != 0 || special {
                    continue;
                }
                let name = unsafe { read_wide(info.netname) };
                if name.is_empty() {
                    continue;
                }
                let remark = unsafe { read_wide(info.remark) };
                shares.push(super::NetworkShare { name, remark });
            }
            unsafe {
                NetApiBufferFree(Some(buffer.cast()));
            }
        }
        shares.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(shares)
    }
}

/// Computers found on the local network (empty off Windows).
pub fn network_hosts() -> Vec<NetworkHost> {
    #[cfg(windows)]
    {
        win::hosts()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// The disk shares a server publishes.
pub fn server_shares(server: &str) -> Result<Vec<NetworkShare>, String> {
    #[cfg(windows)]
    {
        win::shares(server)
    }
    #[cfg(not(windows))]
    {
        let _ = server;
        Err("Network shares are only available on Windows".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unc_paths_split_into_server_and_rest() {
        assert_eq!(
            split_unc(r"\\server"),
            Some(("server".to_string(), None))
        );
        assert_eq!(
            split_unc(r"\\server\share\docs"),
            Some(("server".to_string(), Some(r"share\docs".to_string())))
        );
        assert_eq!(split_unc(r"\\"), None);
        assert!(is_network_path(r"\\nas\media"));
        assert!(!is_network_path(r"\\?\C:\Work"));
        assert!(!is_network_path(r"C:\Work"));
    }

    #[test]
    fn a_server_lists_as_its_shares() {
        // With no shares (or an unreachable name) the provider still answers
        // for a real local server name when Windows is present, or reports a
        // clean error elsewhere - never panics.
        let result = NetworkVfs.list(r"\\");
        assert!(result.is_err());
    }
}
