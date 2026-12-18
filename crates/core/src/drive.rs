use serde::{Deserialize, Serialize};

/// A mounted volume as reported by the OS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveInfo {
    /// Display name, e.g. `C:`.
    pub name: String,
    /// Root path used for navigation, e.g. `C:\`.
    pub mount_point: String,
    /// Volume label, when one is set.
    pub label: Option<String>,
    /// Filesystem name, e.g. `NTFS`.
    pub file_system: Option<String>,
    pub kind: DriveKind,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub available_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DriveKind {
    Fixed,
    Removable,
    Network,
    Optical,
    Ram,
    Unknown,
}
