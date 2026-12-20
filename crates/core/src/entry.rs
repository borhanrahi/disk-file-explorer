use serde::{Deserialize, Serialize};

/// What a vfs entry actually is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EntryKind {
    Directory,
    File,
}

/// A single file or folder inside a listing.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryInfo {
    pub name: String,
    pub path: String,
    pub kind: EntryKind,
    pub size: u64,
    pub modified_ms: Option<u64>,
    pub created_ms: Option<u64>,
    /// Last access time; absent for providers that don't report one.
    #[serde(default)]
    pub accessed_ms: Option<u64>,
    pub extension: Option<String>,
    pub hidden: bool,
    pub readonly: bool,
    pub symlink: bool,
}

/// One directory worth of entries, plus the context needed to navigate.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirListing {
    /// Normalized absolute path that was actually read.
    pub path: String,
    /// Parent directory, `None` at a drive root.
    pub parent: Option<String>,
    pub entries: Vec<EntryInfo>,
    /// Entries we were not allowed to stat, rather than failing the whole listing.
    pub read_errors: u32,
}
