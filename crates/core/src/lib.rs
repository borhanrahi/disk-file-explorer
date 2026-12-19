//! Shared domain types for Disk File Explorer.
//!
//! Everything here is UI-agnostic and serializable so the GPUI shell, the
//! virtual file systems and (later) the disk scanner can all speak the same
//! language.

pub mod apps;
pub mod drive;
pub mod entry;
pub mod location;
pub mod nameindex;
pub mod organize;
pub mod rename;
pub mod startup;
pub mod treemap;

pub use apps::{
    InstallScope, InstalledApp, Leftover, LeftoverKind, LeftoverReport, LeftoverTier, ScanMode,
    is_system_app, normalize_uninstall_command, split_uninstall_command,
};
pub use drive::{DriveInfo, DriveKind};
pub use entry::{DirListing, EntryInfo, EntryKind};
pub use location::Location;
pub use startup::StartupEntry;
