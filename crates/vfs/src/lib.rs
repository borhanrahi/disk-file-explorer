//! The virtual file system layer.
//!
//! Phase 1 ships the local (physical) provider. Archive providers (zip, rar,
//! 7z, iso...) plug into the same [`VfsProvider`] trait later, which is what
//! lets `C:\backup.rar\docs\` behave like an ordinary folder in the UI.

pub mod apps;
pub mod archive;
pub mod cache;
pub mod clean;
pub mod cleanup;
pub mod convert;
pub mod drives;
pub mod elevate;
pub mod folder_cache;
pub mod ftp;
pub mod games;
pub mod health;
pub mod holders;
pub mod hotkey;
pub mod icons;
pub mod install_monitor;
pub mod install_trace_file;
pub mod leftovers;
pub mod local;
pub mod locations;
pub mod low_disk;
pub mod media;
mod mft;
pub mod nameindex;
pub mod network;
pub mod organize;
pub mod package_icons;
pub mod preview;
pub mod preview_extra;
pub mod processes;
pub mod properties;
pub mod protection;
pub mod quarantine;
pub mod recycle;
pub mod remote;
pub mod scan;
pub mod settings;
pub mod sftp;
pub mod shell;
pub mod snapshot;
pub mod startup;
pub mod subtitle;
pub mod terminal;
pub mod transfer;
pub mod update;

use std::io::Read;
use std::path::Path;

use dfe_core::{DirListing, EntryInfo};

pub use apps::{
    app_is_registered, cached_installed_apps, installed_apps, measure_app_sizes, run_uninstaller,
    save_installed_apps,
};
pub use archive::{
    ArchiveChange, ArchiveEntryInfo, ArchiveFormat, ArchiveVfs, can_create_rar, create_archive,
    edit_archive, extract_archive, is_archive_file, is_archive_path, is_inside_archive,
    list_archive_entries,
};
pub use cleanup::{
    CleanProgress, DuplicateGroup, clean_junk, clean_junk_with_progress, dir_size,
    empty_recycle_bin, find_duplicates, find_empty_folders, junk_sizes, recycle_bin_size,
    remove_empty_folders,
};
pub use drives::list_drives;
pub use elevate::{
    claim_single_instance, focus_existing_window, is_elevated, relaunch_elevated,
    release_single_instance, run_elevated, run_elevated_detached,
};
pub use ftp::FtpVfs;
pub use games::game_apps;
pub use health::{DriveHealth, drive_health, drive_health_elevated, run_health_helper};
pub use holders::file_holders;
pub use icons::{IconImage, app_icons};
pub use install_monitor::{
    MonitorState, MonitorStatus, MonitorTraceSummary, cancel_install_monitor,
    finish_install_monitor, monitor_status, start_install_monitor, validate_installer,
};
pub use install_trace_file::{
    TRACE_FILE_EXTENSION, TraceFileError, TraceImportSummary, TraceSummary, build_trace_file,
    delete_trace, import_trace_file, list_traces, trace_file_name, trace_installed_here,
};
pub use leftovers::{delete_registry_key, scan_leftovers};
pub use local::LocalVfs;
pub use locations::{
    home_path, junk_is_safe, junk_locations, junk_requires_admin, known_locations,
};
pub use low_disk::{
    LowDrive, find_low_drives, low_disk_message, low_drives_from_cached, normalize_low_disk_percent,
};
pub use media::{
    is_audio_extension, is_media_extension, is_media_file, is_video_extension, is_video_file,
    waveform,
};
pub use mft::{scan_mft_subtree, scan_mft_subtree_indexed};
pub use network::{
    NetworkHost, NetworkShare, NetworkVfs, is_network_path, network_hosts, server_shares,
};
pub use preview::{PdfPage, PreviewImage, decode_image_file, render_pdf_page, shell_thumbnail};
pub use preview_extra::{CsvTable, EmailPreview, has_rtl, hex_head, hex_row, load_csv, parse_eml};
pub use processes::{app_is_running, junk_app, running_apps, running_process_paths};
pub use protection::protected_reason;
pub use recycle::{
    RECYCLE_PATH, RecycleVfs, disk_path as recycle_disk_path, is_inside_recycle, is_recycle_path,
    original_path as recycle_original_path, purge_recycled, restore_recycled,
};
pub use remote::{RemoteQuestion, is_remote_path, materialize_remote};
pub use scan::{
    ExtensionStat, FileStat, ScanNode, ScanProgress, ScanResult, scan, scan_fresh,
    scan_with_progress,
};
pub use sftp::SftpVfs;
pub use startup::{delete_startup_entry, set_startup_enabled, startup_entries};
pub use subtitle::{SubtitleCue, cue_at, find_sidecar, load_subtitles};
pub use transfer::{
    TransferOutcome, TransferProgress, copy_tree, copy_tree_journaled, move_tree, remove_path,
};

/// True for "C:", "C:\" and similar drive roots.
pub fn is_drive_root(path: &str) -> bool {
    mft::drive_root(path).is_some()
}

/// A `Command` for console programs the app runs in the background, with no
/// console window flashing on Windows.
pub fn hidden_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[allow(unused_mut)]
    let mut command = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Where the app keeps its own data (scan index, quarantine, reports).
pub fn data_dir() -> Option<std::path::PathBuf> {
    let base = dirs::data_local_dir()?;
    let dir = base.join("rustex");
    // Carry settings, sessions and caches over from the old app name once.
    if !dir.exists() {
        let old = base.join("disk-file-explorer");
        if old.is_dir() {
            let _ = std::fs::rename(&old, &dir);
        }
    }
    Some(dir)
}

/// True when this process can read the raw volume for `path`, i.e. it runs
/// with administrator rights (or the volume is otherwise accessible).
pub fn has_volume_access(path: &str) -> bool {
    mft::has_volume_access(path)
}

/// Entries of the user's SendTo folder, as (label, path). The folder is how
/// Explorer's "Send to" menu is extended, so the app reads the same list.
pub fn send_to_targets() -> Vec<(String, String)> {
    let Some(appdata) = std::env::var_os("APPDATA") else {
        return Vec::new();
    };
    let dir = std::path::PathBuf::from(appdata)
        .join("Microsoft")
        .join("Windows")
        .join("SendTo");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items: Vec<(String, String)> = entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let label = path.file_stem()?.to_string_lossy().to_string();
            Some((label, path.to_string_lossy().to_string()))
        })
        .collect();
    items.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    items
}

/// Anything that can be browsed like a folder.
pub trait VfsProvider: Send + Sync {
    fn list(&self, path: &str) -> Result<DirListing, VfsError>;
    fn metadata(&self, path: &str) -> Result<EntryInfo, VfsError>;
    fn open(&self, path: &str) -> Result<Box<dyn Read + Send>, VfsError>;
}

#[derive(Debug, thiserror::Error)]
pub enum VfsError {
    #[error("Could not access {path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("{0}")]
    Unsupported(String),
}

impl VfsError {
    pub fn io(path: impl AsRef<Path>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.as_ref().display().to_string(),
            source,
        }
    }
}
