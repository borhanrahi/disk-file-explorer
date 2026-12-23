use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use dfe_core::{
    DriveInfo, EntryInfo, EntryKind, InstallScope, InstalledApp, LeftoverReport, Location, ScanMode,
};
use gpui::{
    Animation, AnimationExt, AnyElement, ClickEvent, Context, Div, FocusHandle, FontWeight,
    ParentElement, Render, RenderImage, ScrollStrategy, StatefulInteractiveElement, Styled,
    Subscription, Task, UniformListScrollHandle, Window, deferred, div, millis, prelude::*, px,
    rgb, rgba,
};

use dfe_vfs::{
    DuplicateGroup, ScanResult, TransferProgress, cached_installed_apps, copy_tree_journaled,
    installed_apps, move_tree, remove_path, save_installed_apps, snapshot::Snapshot,
};

use crate::icons;
use crate::state::{
    Column, CompareRow, GroupBy, Pane, QuickFilter, SortKey, Tab, ViewMode, initial_state,
};
use crate::{theme, ui};

mod components;
mod media_engine;
mod mpv;

#[derive(Clone)]
enum PaletteCommand {
    Navigate(String),
    NewTab,
    CloseTab,
    Refresh,
    ToggleHidden,
    ToggleView,
    ToggleDetails,
    EditPath,
    CopyPath,
    Rename,
    NewFolder,
    NewFile,
    Delete,
    Restore,
    EmptyRecycle,
    Copy,
    Cut,
    Paste,
    QuickLook,
    Terminal,
    DiskUsage,
    Uninstaller,
    ToggleSplit,
    ComparePanes,
    TogglePreview,
    Sessions,
    NewWindow,
    PinTab,
    RenameTab,
    ConnectRemote,
    QuickSearch,
    Convert,
    Organize,
    AddToShelf,
    ToggleShelf,
    ClearShelf,
}

#[derive(Clone)]
pub(crate) struct PaletteItem {
    label: String,
    hint: String,
    icon: &'static [u8],
    command: PaletteCommand,
}

#[derive(Clone)]
struct NameEdit {
    path: String,
    draft: String,
}

/// Right-click menu attached to one tab in the strip.
#[derive(Clone, Copy)]
pub(crate) struct TabMenuState {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) index: usize,
}

/// A tab drag in progress: where it started and where the pointer is now.
#[derive(Clone)]
pub(crate) struct TabDrag {
    pub(crate) index: usize,
    pub(crate) title: String,
    pub(crate) start: (f32, f32),
    pub(crate) pointer: (f32, f32),
}

/// Destructive Recycle Bin actions ask once before they run.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecycleConfirm {
    Purge,
    Empty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppPage {
    Explorer,
    Dashboard,
    DiskAnalyzer,
    Media,
    Storage,
    JunkCleaner,
    Uninstaller,
    Settings,
}

impl AppPage {
    pub(crate) fn key(self) -> &'static str {
        match self {
            AppPage::Explorer => "explorer",
            AppPage::Dashboard => "dashboard",
            AppPage::DiskAnalyzer => "disk-analyzer",
            AppPage::Media => "media",
            AppPage::Storage => "storage",
            AppPage::JunkCleaner => "junk-cleaner",
            AppPage::Uninstaller => "uninstaller",
            AppPage::Settings => "settings",
        }
    }

    pub(crate) fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "explorer" => AppPage::Explorer,
            "dashboard" => AppPage::Dashboard,
            "disk-analyzer" => AppPage::DiskAnalyzer,
            "media" => AppPage::Media,
            "storage" => AppPage::Storage,
            "junk-cleaner" => AppPage::JunkCleaner,
            "uninstaller" => AppPage::Uninstaller,
            "settings" => AppPage::Settings,
            _ => return None,
        })
    }

    /// The tab label for this page: the sidebar item's name, not a folder.
    pub(crate) fn title(self) -> &'static str {
        crate::i18n::t(match self {
            AppPage::Explorer => "page-explorer",
            AppPage::Dashboard => "page-dashboard",
            AppPage::DiskAnalyzer => "page-disk-analyzer",
            AppPage::Media => "page-media",
            AppPage::Storage => "page-storage",
            AppPage::JunkCleaner => "page-junk-cleaner",
            AppPage::Uninstaller => "page-uninstaller",
            AppPage::Settings => "page-settings",
        })
    }
}

/// What the in-app Explorer picker is choosing for Install with monitoring.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstallMonitorPick {
    Installer,
    Traces,
    ExportFolder,
}

#[derive(Clone)]
pub(crate) struct InstallMonitorExportRequest {
    pub id: Option<String>,
    pub file_name: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnalyzerView {
    Treemap,
    Sunburst,
    Largest,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TreeSort {
    Name,
    Size,
    Allocated,
    Items,
    Files,
    Folders,
    Modified,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppChip {
    All,
    Large,
    User,
    Machine,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppsTab {
    Apps,
    System,
    Startup,
}

#[derive(Clone, Copy)]
enum NavAction {
    Explorer,
    Dashboard,
    Disk,
    Storage,
    JunkCleaner,
    Media,
    Uninstaller,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileClipboardMode {
    Copy,
    Cut,
}

#[derive(Clone)]
struct FileClipboard {
    paths: Vec<String>,
    mode: FileClipboardMode,
}

/// What to do with one target that already exists.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConflictChoice {
    Replace,
    Skip,
    KeepBoth,
}

/// The "these already exist" prompt shown before a paste writes anything.
pub(crate) struct ConflictPrompt {
    pub destination: String,
    pub mode: FileClipboardMode,
    /// Everything being pasted; only `items` have a decision.
    pub sources: Vec<String>,
    pub items: Vec<ConflictItem>,
}

pub(crate) struct ConflictItem {
    pub source: String,
    pub name: String,
    pub choice: ConflictChoice,
}

struct TransferState {
    label: String,
    progress: TransferProgress,
}

#[derive(Clone)]
struct QuickLook {
    entry: EntryInfo,
    body: QuickLookBody,
    /// 1.0 fits the image to the panel; larger values zoom in and scroll.
    zoom: f32,
    /// Bumped on every open and page turn so late loads for an old file are dropped.
    token: u64,
}

#[derive(Clone)]
enum ImageState {
    Loading,
    Ready(Arc<RenderImage>),
    Empty,
    Failed(String),
}

/// Which flyout of the right-click menu is open.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContextSubmenu {
    Archive,
    SendTo,
    New,
}

/// The searchable language picker opened from Settings.
#[derive(Clone, Default)]
pub(crate) struct LanguagePicker {
    pub query: String,
    pub active: usize,
}

#[derive(Clone)]
struct ContextMenuState {
    x: f32,
    y: f32,
    has_target: bool,
    /// Set when the menu acts on an item outside the current listing
    /// (for example a row in the disk analyzer).
    target: Option<String>,
    /// Which flyout is open, if any.
    submenu: Option<ContextSubmenu>,
    /// True when the row trigger is being hovered.
    row_hovered: bool,
    /// True when the flyout panel is being hovered.
    flyout_hovered: bool,
}

impl ContextMenuState {
    fn new(x: f32, y: f32, has_target: bool, target: Option<String>) -> Self {
        Self {
            x,
            y,
            has_target,
            target,
            submenu: None,
            row_hovered: false,
            flyout_hovered: false,
        }
    }
}

#[derive(Clone, Copy)]
enum ContextAction {
    Open,
    NewTab,
    ContainingFolder,
    OpenWith,
    Properties,
    /// The real Explorer menu, drawn by Windows itself.
    ShellMenu,
    QuickLook,
    Rename,
    Copy,
    Cut,
    Paste,
    Delete,
    Restore,
    Purge,
    EmptyRecycle,
    CopyPath,
    Reveal,
    Extract,
    PlayMedia,
    AddToZip,
    AddTo7z,
    AddToTarZst,
    AddToRar,
    Convert,
    Organize,
    AddToShelf,
    SendToDevice,
    NewFolder,
    NewFile,
    NewMarkdown,
    NewJson,
    NewBitmap,
    DiskAnalyzer,
    Storage,
    JunkCleaner,
    Terminal,
    Refresh,
}

#[derive(Clone)]
enum QuickLookBody {
    Text(String),
    Markdown(String),
    Csv(dfe_vfs::CsvTable),
    Email(dfe_vfs::EmailPreview),
    Hex {
        bytes: Arc<Vec<u8>>,
        total: u64,
    },
    Archive(Vec<dfe_vfs::ArchiveEntryInfo>),
    Document(String),
    Image(ImageState),
    Pdf {
        image: ImageState,
        page: u32,
        pages: u32,
    },
    Font {
        family: String,
        style: String,
        glyphs: u16,
    },
    Audio(ImageState),
    Video(ImageState),
    Folder,
    Binary,
    Error(String),
}

/// Selection key for the Recycle Bin pseudo-row in the junk list.
pub(crate) const RECYCLE_BIN: &str = "::recycle-bin";

/// The uninstall dialog's steps, in the order the person walks them.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum UninstallStep {
    Confirm,
    Running,
    StillInstalled,
    Review,
    Done,
}

/// One uninstall, from the confirmation to the quarantine summary.
pub(crate) struct UninstallWizard {
    pub(crate) app: InstalledApp,
    pub(crate) step: UninstallStep,
    pub(crate) scan_after: bool,
    pub(crate) auto_remove: bool,
    pub(crate) mode: ScanMode,
    pub(crate) summary: String,
    pub(crate) quarantined: usize,
    pub(crate) deleted: usize,
    pub(crate) batch: Option<String>,
    pub(crate) failed: usize,
    pub(crate) bytes: u64,
    pub(crate) scanned: bool,
}

pub struct ExplorerApp {
    focus: FocusHandle,
    /// One pane normally, two when the window is split.
    panes: Vec<Pane>,
    active_pane: usize,
    drives: Vec<DriveInfo>,
    locations: Vec<Location>,
    junk_stats: Vec<(String, String, u64)>,
    clean_rules: Vec<dfe_vfs::clean::ScannedRule>,
    clean_exclusions: usize,
    junk_scan_cancel: Option<Arc<AtomicBool>>,
    junk_scanning: bool,
    junk_task: Option<Task<()>>,
    junk_selected: HashSet<String>,
    recycle_size: u64,
    open_apps: Vec<String>,
    junk_progress: Option<dfe_vfs::clean::JobStatus>,
    junk_ticker: Option<Task<()>>,
    deep_armed: bool,
    duplicates: Option<Vec<DuplicateGroup>>,
    duplicates_scanning: bool,
    duplicate_task: Option<Task<()>>,
    wipe_task: Option<Task<()>>,
    recycle_task: Option<Task<()>>,
    recycle_confirm: Option<RecycleConfirm>,
    details_open: bool,
    palette_open: bool,
    palette_query: String,
    palette_active: usize,
    sort_menu_open: bool,
    view_menu_open: bool,
    view_menu_pos: (f32, f32),
    /// The "Group by" flyout of the view menu is open.
    view_group_open: bool,
    sort_menu_pos: (f32, f32),
    name_edit: Option<NameEdit>,
    file_clipboard: Option<FileClipboard>,
    transfer: Option<TransferState>,
    transfer_task: Option<Task<()>>,
    transfer_ticker: Option<Task<()>>,
    extract_task: Option<Task<()>>,
    archive_task: Option<Task<()>>,
    /// The Media Engine player state, while a file is loaded.
    media: Option<components::media::MediaPlayerUi>,
    media_generation: u64,
    media_tick: Option<Task<()>>,
    media_task: Option<Task<()>>,
    /// A file handed to the app with `--play`, opened after the first render
    /// remembers the native window handle.
    pending_media_open: Option<String>,
    quick_look: Option<QuickLook>,
    quick_look_task: Option<Task<()>>,
    quick_look_token: u64,
    /// The right-hand live preview of the selected entry.
    side_preview: Option<QuickLook>,
    side_preview_task: Option<Task<()>>,
    side_preview_token: u64,
    /// Downscaled card previews, keyed by path. Bounded on purpose: gpui's
    /// own image cache would keep the full-size decode of every picture.
    thumbnails: HashMap<String, Arc<RenderImage>>,
    /// Paths being decoded right now.
    thumbnail_pending: HashSet<String>,
    /// Paths with no preview; not retried every frame.
    thumbnail_failed: HashSet<String>,
    thumbnail_task: Option<Task<()>>,
    context_menu: Option<ContextMenuState>,
    page: AppPage,
    analyzer_view: AnalyzerView,
    tree_expanded: HashSet<String>,
    tree_filter: String,
    tree_filter_editing: bool,
    tree_sort: TreeSort,
    tree_sort_desc: bool,
    /// Which page of folder rows is shown (the treemap keeps everything).
    tree_page: usize,
    /// Extension clicked in the analyzer sidebar; filters the file list.
    analyzer_ext_filter: Option<String>,
    /// Files of that extension, gathered once per click.
    analyzer_ext_files: Vec<dfe_vfs::FileStat>,
    /// Treemap drill-down root and last clicked file.
    treemap_root: Option<String>,
    treemap_focus: Option<String>,
    /// The folder the analyzer last worked on, restored from the sidebar.
    analyzer_path: Option<String>,
    apps: Vec<InstalledApp>,
    apps_loaded: bool,
    /// The inventory is being read again in the background.
    apps_scanning: bool,
    apps_task: Option<Task<()>>,
    apps_filter: String,
    apps_filter_editing: bool,
    apps_chip: AppChip,
    apps_tab: AppsTab,
    startup: Vec<dfe_core::StartupEntry>,
    startup_loaded: bool,
    app_selection: Vec<String>,
    app_active: Option<String>,
    app_task: Option<Task<()>>,
    app_sizes: HashMap<String, u64>,
    app_sizes_task: Option<Task<()>>,
    /// Extracted real icons, ready to draw. Rows show the letter tile until
    /// their icon arrives; extraction runs off the UI thread.
    app_icons: HashMap<String, Arc<RenderImage>>,
    app_icons_task: Option<Task<()>>,
    running_paths: Vec<String>,
    leftover: Option<LeftoverReport>,
    inspect_target: Option<InstalledApp>,
    leftover_scanning: bool,
    leftover_task: Option<Task<()>>,
    leftover_selected: HashSet<String>,
    leftover_failed: HashSet<String>,
    leftover_holders: Vec<String>,
    /// Which process holds each failed item, named on its own row.
    leftover_holder_by_path: HashMap<String, Vec<String>>,
    quarantine_batches: Vec<dfe_vfs::quarantine::QuarantineBatch>,
    drive_health: Vec<dfe_vfs::DriveHealth>,
    health_scanning: bool,
    health_task: Option<Task<()>>,
    leftover_deleting: bool,
    confirm_registry: bool,
    confirm_force: bool,
    leftover_mode: ScanMode,
    wizard: Option<UninstallWizard>,
    install_monitor_open: bool,
    install_monitor_installer: String,
    install_monitor_pick: Option<InstallMonitorPick>,
    install_monitor_export_request: Option<InstallMonitorExportRequest>,
    install_monitor_export_dir: Option<String>,
    install_monitor_exported_path: Option<String>,
    monitor_status: dfe_vfs::MonitorStatus,
    install_monitor_starting: bool,
    install_monitor_transferring: bool,
    install_monitor_error: Option<String>,
    install_monitor_file_error: Option<String>,
    install_monitor_traces: Vec<dfe_vfs::TraceSummary>,
    install_monitor_poll_task: Option<Task<()>>,
    install_monitor_action_task: Option<Task<()>>,
    scan_open: bool,
    scan_running: bool,
    scan: Option<Arc<ScanResult>>,
    scan_task: Option<Task<()>>,
    /// Bumped whenever a scan starts or is cancelled so a late result from an
    /// old task can never overwrite the current tree.
    scan_generation: u64,
    scanning_path: Option<String>,
    scan_progress: Option<Arc<dfe_vfs::ScanProgress>>,
    scan_progress_view: Option<(u64, u64, u64)>,
    scan_cache: HashMap<String, Arc<ScanResult>>,
    elevate_prompt: bool,
    elevate_asked: bool,
    /// True while an elevated restart is starting, so a second click cannot
    /// open a second elevated window.
    relaunching: bool,
    /// True from the moment an elevated read starts until its result lands.
    elevated_read: bool,
    /// When this window last became active; a click that only focuses the
    /// window must not also press whatever sat under the pointer.
    activated_at: Instant,
    _activation: Option<Subscription>,
    elevate_task: Option<Task<()>>,
    watch_task: Option<Task<()>>,
    snapshot: Option<Snapshot>,
    /// Analyzer delta against the last saved snapshot, computed once per scan.
    scan_changes: Option<(String, i64, Vec<dfe_vfs::snapshot::FolderDelta>)>,
    notice: Option<String>,
    notice_task: Option<Task<()>>,
    /// Persisted workspace state: layouts, colour tags, shelf, sessions.
    settings: dfe_vfs::settings::Settings,
    /// Right-click menu on a tab.
    tab_menu: Option<TabMenuState>,
    /// Inline rename of a tab, by index.
    tab_name_edit: Option<(usize, String)>,
    /// A tab being dragged towards its own window.
    tab_drag: Option<TabDrag>,
    /// Right after a drag-out, the click that follows must not select a tab.
    tab_drag_guard: Option<Instant>,
    /// The saved-sessions overlay.
    sessions_open: bool,
    session_name: String,
    /// Only the launch window writes the session file.
    persist_session: bool,
    /// The window's logical width, refreshed every render so toolbars can
    /// collapse to fit narrow panes.
    window_width: f32,
    window_height: f32,
    /// Network computers discovered for the sidebar.
    network_hosts: Vec<dfe_vfs::NetworkHost>,
    network_task: Option<Task<()>>,
    /// The password or server-key question a remote listing asked.
    remote_ask: Option<components::remote::RemoteAsk>,
    /// The "Connect to a server" prompt's draft address.
    remote_connect: Option<String>,
    /// The right-hand live preview of the selected file.
    preview_open: bool,
    /// The Shelf: a holding tray of paths the user collected.
    shelf_open: bool,
    /// The pane-compare report, when the user asked for one.
    compare: Option<Vec<CompareRow>>,
    /// The Convert panel for the selected files.
    convert: Option<components::convert::ConvertState>,
    convert_task: Option<Task<()>>,
    /// The organizer's rules, preview and undo panel.
    organizer: Option<components::organizer::OrganizerState>,
    organizer_task: Option<Task<()>>,
    /// Quick search: the panel, the per-drive name indexes and the build state.
    quick_search: Option<components::quick_search::QuickSearchState>,
    search_indexes: HashMap<String, Arc<dfe_vfs::nameindex::NameIndex>>,
    search_progress: HashMap<String, Arc<dfe_vfs::nameindex::IndexProgress>>,
    search_building: HashSet<String>,
    search_tasks: Vec<Task<()>>,
    search_task: Option<Task<()>>,
    /// Watches the process-wide Alt+Space hotkey.
    hotkey_task: Option<Task<()>>,
    /// Bumped on every navigation so a streamed listing from an old folder is
    /// dropped instead of painting into the new one.
    listing_generation: u64,
    /// Stops the background folder read when the user navigates away.
    listing_cancel: Option<Arc<AtomicBool>>,
    listing_task: Option<Task<()>>,
    /// Bulk rename over a multi-selection.
    bulk_rename: Option<components::bulk_rename::BulkRenameState>,
    bulk_rename_task: Option<Task<()>>,
    /// The pairs an undo removed, for Ctrl+Y.
    redo_moves: Option<Vec<(String, String)>>,
    /// Nearby Send: the service, nearby devices, offers, pairing and transfers.
    nearby: components::nearby::NearbyState,
    /// The GitHub update check: the release on offer and its download.
    update: components::update::UpdateState,
    update_task: Option<Task<()>>,
    /// The open tabbed Properties sheet, if any.
    properties: Option<components::properties::PropertiesState>,
    /// The paste conflict prompt, while the user is deciding.
    conflict: Option<ConflictPrompt>,
    /// A crashed copy's journal, waiting for Resume or Discard.
    resume_copy: Option<Vec<(PathBuf, PathBuf)>>,
    /// The searchable language picker, while it is open.
    language_picker: Option<LanguagePicker>,
    /// Folder sizes computed on demand, keyed by path.
    folder_sizes: std::collections::HashMap<String, u64>,
    /// A folder size is being computed right now, keyed by path.
    folder_size_calculating: Option<String>,
    folder_size_task: Option<Task<()>>,
    /// Where the left button went down on a file row, for starting a drag.
    drag_origin: Option<(f32, f32)>,
}

impl ExplorerApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::create(window, cx, None)
    }

    /// A second window opened for a dragged-out tab or "Open in new window".
    pub(crate) fn new_window(window: &mut Window, cx: &mut Context<Self>, path: String) -> Self {
        Self::create(window, cx, Some(path))
    }

    fn create(window: &mut Window, cx: &mut Context<Self>, start: Option<String>) -> Self {
        let args: Vec<String> = std::env::args().collect();
        let start_given = start.is_some();
        let junk_cleaner = !start_given && args.iter().any(|arg| arg == "--junk-cleaner");
        let uninstaller = !start_given && args.iter().any(|arg| arg == "--uninstaller");
        let analyzer_target = args
            .iter()
            .position(|arg| arg == "--disk-analyzer")
            .and_then(|index| args.get(index + 1))
            .cloned()
            .map(|target| launch_target(&target))
            .filter(|_| !start_given);
        let media_target = args
            .iter()
            .position(|arg| arg == "--play")
            .and_then(|index| args.get(index + 1))
            .cloned()
            .filter(|_| !start_given);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let settings = dfe_vfs::settings::load();
        theme::apply(&settings.theme_mode, &settings.accent);
        crate::i18n::apply(&settings.language);
        crate::state::set_size_units(&settings.size_units);
        let (drives, mut locations, _start, tab) = initial_state();
        let mut panes: Vec<Pane> = Vec::new();
        if let Some(path) = start {
            let mut tab = Tab::new(path);
            let _ = tab.load();
            panes.push(Pane::new(tab));
        }
        if panes.is_empty() {
            panes.push(Pane::new(tab));
        }
        // NETWORK and REMOTE sections read from these lists as they arrive.
        locations.retain(|location| !location.id.is_empty());
        let mut app = Self {
            focus,
            panes,
            active_pane: 0,
            drives,
            locations,
            junk_stats: Vec::new(),
            clean_rules: Vec::new(),
            clean_exclusions: dfe_vfs::clean::user_exclusions().len(),
            junk_scan_cancel: None,
            junk_scanning: false,
            junk_task: None,
            junk_selected: HashSet::new(),
            recycle_size: 0,
            open_apps: Vec::new(),
            junk_progress: None,
            junk_ticker: None,
            deep_armed: false,
            duplicates: None,
            duplicates_scanning: false,
            duplicate_task: None,
            wipe_task: None,
            recycle_task: None,
            recycle_confirm: None,
            details_open: false,
            palette_open: false,
            palette_query: String::new(),
            palette_active: 0,
            sort_menu_open: false,
            view_menu_open: false,
            view_menu_pos: (12., 132.),
            view_group_open: false,
            sort_menu_pos: (12., 132.),
            name_edit: None,
            file_clipboard: None,
            transfer: None,
            transfer_task: None,
            transfer_ticker: None,
            extract_task: None,
            archive_task: None,
            media: None,
            media_generation: 0,
            media_tick: None,
            media_task: None,
            pending_media_open: media_target,
            quick_look: None,
            quick_look_task: None,
            quick_look_token: 0,
            side_preview: None,
            side_preview_task: None,
            side_preview_token: 0,
            thumbnails: HashMap::new(),
            thumbnail_pending: HashSet::new(),
            thumbnail_failed: HashSet::new(),
            thumbnail_task: None,
            context_menu: None,
            page: AppPage::Dashboard,
            analyzer_view: AnalyzerView::Treemap,
            tree_expanded: HashSet::new(),
            tree_filter: String::new(),
            tree_filter_editing: false,
            tree_sort: TreeSort::Size,
            tree_sort_desc: true,
            tree_page: 0,
            analyzer_ext_filter: None,
            analyzer_ext_files: Vec::new(),
            treemap_root: None,
            treemap_focus: None,
            analyzer_path: None,
            apps: Vec::new(),
            apps_loaded: false,
            apps_scanning: false,
            apps_task: None,
            apps_filter: String::new(),
            apps_filter_editing: false,
            apps_chip: AppChip::All,
            apps_tab: AppsTab::Apps,
            startup: Vec::new(),
            startup_loaded: false,
            app_selection: Vec::new(),
            app_active: None,
            app_task: None,
            app_sizes: HashMap::new(),
            app_sizes_task: None,
            app_icons: HashMap::new(),
            app_icons_task: None,
            running_paths: Vec::new(),
            leftover: None,
            inspect_target: None,
            leftover_scanning: false,
            leftover_task: None,
            leftover_selected: HashSet::new(),
            leftover_failed: HashSet::new(),
            leftover_holders: Vec::new(),
            leftover_holder_by_path: HashMap::new(),
            quarantine_batches: Vec::new(),
            drive_health: Vec::new(),
            health_scanning: false,
            health_task: None,
            leftover_deleting: false,
            confirm_registry: false,
            confirm_force: false,
            leftover_mode: ScanMode::Moderate,
            wizard: None,
            install_monitor_open: false,
            install_monitor_installer: String::new(),
            install_monitor_pick: None,
            install_monitor_export_request: None,
            install_monitor_export_dir: None,
            install_monitor_exported_path: None,
            monitor_status: dfe_vfs::monitor_status(),
            install_monitor_starting: false,
            install_monitor_transferring: false,
            install_monitor_error: None,
            install_monitor_file_error: None,
            install_monitor_traces: Vec::new(),
            install_monitor_poll_task: None,
            install_monitor_action_task: None,
            scan_open: false,
            scan_running: false,
            scan: None,
            scan_task: None,
            scan_generation: 0,
            scanning_path: None,
            scan_progress: None,
            scan_progress_view: None,
            scan_cache: HashMap::new(),
            elevate_prompt: false,
            elevate_asked: false,
            relaunching: false,
            elevated_read: false,
            activated_at: Instant::now(),
            _activation: None,
            elevate_task: None,
            watch_task: None,
            snapshot: None,
            scan_changes: None,
            notice: None,
            notice_task: None,
            settings,
            preview_open: false,
            shelf_open: false,
            compare: None,
            convert: None,
            convert_task: None,
            organizer: None,
            organizer_task: None,
            quick_search: None,
            search_indexes: HashMap::new(),
            search_progress: HashMap::new(),
            search_building: HashSet::new(),
            search_tasks: Vec::new(),
            search_task: None,
            hotkey_task: None,
            listing_generation: 0,
            listing_cancel: None,
            listing_task: None,
            bulk_rename: None,
            bulk_rename_task: None,
            redo_moves: None,
            tab_menu: None,
            tab_name_edit: None,
            tab_drag: None,
            tab_drag_guard: None,
            sessions_open: false,
            session_name: String::new(),
            persist_session: !start_given,
            window_width: 1360.,
            window_height: 820.,
            network_hosts: Vec::new(),
            network_task: None,
            remote_ask: None,
            remote_connect: None,
            nearby: components::nearby::NearbyState::default(),
            update: components::update::UpdateState::default(),
            update_task: None,
            properties: None,
            conflict: None,
            resume_copy: None,
            language_picker: None,
            folder_sizes: std::collections::HashMap::new(),
            folder_size_calculating: None,
            folder_size_task: None,
            drag_origin: None,
        };
        app.network_task = Some(cx.spawn(async move |this, cx| {
            let hosts = cx
                .background_spawn(async { dfe_vfs::network_hosts() })
                .await;
            this.update(cx, |this, cx| {
                this.network_hosts = hosts;
                this.network_task = None;
                cx.notify();
            })
            .ok();
        }));
        for index in 0..app.panes.len() {
            app.active_pane = index;
            app.apply_folder_layout();
            app.refresh_visible();
        }
        app.active_pane = 0;
        app.start_watcher(cx);
        app.start_nearby_if_enabled(cx);
        // At most one quiet GitHub check a week; the timestamp lives in settings.
        app.start_update_check(cx);
        // A copy interrupted by a crash or power loss offers to continue.
        app.resume_copy = dfe_vfs::transfer::CopyJournal::pending();
        // Low disk warning: first look after a minute, then every five.
        components::low_disk::start_low_disk_watch();
        // Alt+Space anywhere in Windows opens quick search. The listener is
        // process-wide; each window polls the flag it sets.
        static HOTKEY: std::sync::Once = std::sync::Once::new();
        HOTKEY.call_once(|| {
            let _ = dfe_vfs::hotkey::spawn_quick_search_hotkey();
        });
        app.hotkey_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(200))
                    .await;
                if dfe_vfs::hotkey::take_pressed() {
                    this.update(cx, |this, cx| this.open_quick_search(cx)).ok();
                }
            }
        }));
        app._activation = Some(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.activated_at = Instant::now();
                // Coming back from a UAC prompt or a system dialog: the
                // Properties sheet may be showing stale shares or flags.
                if this.properties.is_some() {
                    this.reload_properties(cx);
                }
            }
        }));
        // Relaunched with elevation: land back on the page that asked for it.
        if junk_cleaner {
            app.open_junk_cleaner(cx);
        } else if uninstaller {
            app.open_uninstaller(cx);
        } else if let Some(target) = analyzer_target {
            app.navigate(target, cx);
            app.open_disk_analyzer(cx);
        } else if start_given {
            app.page = app.tab().page;
            if app.page == AppPage::Settings {
                app.nearby_page_opened(cx);
            }
        } else {
            // Normal launch always starts with one fresh tab on the Dashboard.
            // Named sessions stay available from the Sessions menu.
            app.open_dashboard(cx);
        }
        app
    }

    /// Poll the open folder every couple of seconds so external changes show up
    /// without a manual refresh, and drop cached scans that went stale.
    fn start_watcher(&mut self, cx: &mut Context<Self>) {
        self.watch_task = Some(cx.spawn(async move |this, cx| {
            let mut last: Option<(String, std::time::SystemTime)> = None;
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
                // Mounted drives and their free space refresh on the same beat,
                // so the sidebar and dashboard capacity stay current.
                let drives = cx.background_spawn(async { dfe_vfs::list_drives() }).await;
                this.update(cx, |this, cx| {
                    if this.drives != drives {
                        this.drives = drives;
                        cx.notify();
                    }
                })
                .ok();
                let Ok(path) = this.read_with(cx, |this, _| this.current_path()) else {
                    break;
                };
                // While a scan runs, its counters are the live progress view.
                let progress = this
                    .read_with(cx, |this, _| this.scan_progress.clone())
                    .ok()
                    .flatten();
                if let Some(progress) = progress {
                    let view = (progress.files(), progress.dirs(), progress.bytes());
                    this.update(cx, |this, cx| {
                        this.scan_progress_view = Some(view);
                        cx.notify();
                    })
                    .ok();
                }
                let Ok(stamp) = std::fs::metadata(&path).and_then(|metadata| metadata.modified())
                else {
                    continue;
                };
                let changed = last.as_ref().is_some_and(|(last_path, last_stamp)| {
                    last_path == &path && *last_stamp != stamp
                });
                last = Some((path.clone(), stamp));
                if !changed {
                    continue;
                }
                // A cached folder tree is cheap to re-read, so an add, rename
                // or delete inside the folder being analyzed refreshes it on
                // its own. A whole drive is not cheap, so it waits for the
                // index window or an explicit Rescan.
                let auto_refresh = this
                    .read_with(cx, |this, _| {
                        this.page == AppPage::DiskAnalyzer
                            && !dfe_vfs::is_drive_root(&this.current_path())
                    })
                    .unwrap_or(false);
                this.update(cx, |this, cx| {
                    this.stop_listing();
                    let active = this.active_pane;
                    if let Some(pane) = this.panes.get_mut(active) {
                        if let Some(tab) = pane.tabs.get_mut(pane.active) {
                            let _ = tab.load();
                        }
                    }
                    this.refresh_visible();
                    let prefix = path.to_ascii_lowercase();
                    this.scan_cache
                        .retain(|key, _| !key.to_ascii_lowercase().starts_with(&prefix));
                    // The name index for this volume no longer matches the disk:
                    // drop it so quick search rebuilds it from the next read.
                    if let Some(root) = volume_root(&path) {
                        this.search_indexes.remove(&root);
                        if let Some(index) = dfe_vfs::nameindex::index_path(&root) {
                            let _ = std::fs::remove_file(index);
                        }
                    }
                    dfe_vfs::folder_cache::discard_all();
                    if auto_refresh {
                        this.notice = Some("Folder changed \u{b7} refreshing".to_string());
                        this.rescan(cx);
                    }
                    cx.notify();
                })
                .ok();
            }
        }));
    }

    /// The pane every control and shortcut acts on.
    fn pane(&self) -> &Pane {
        &self.panes[self.active_pane.min(self.panes.len() - 1)]
    }

    fn pane_mut(&mut self) -> &mut Pane {
        let index = self.active_pane.min(self.panes.len() - 1);
        &mut self.panes[index]
    }

    /// Sidebar width shrinks on narrow windows to leave the panes room.
    pub(crate) fn sidebar_width(&self) -> f32 {
        if self.window_width < 980. {
            176.
        } else {
            theme::SIDEBAR_W
        }
    }

    /// Roughly how wide one pane's content area is, for responsive toolbars.
    pub(crate) fn pane_width(&self) -> f32 {
        let chrome = self.sidebar_width() + 36.;
        let count = self.panes.len().max(1) as f32;
        ((self.window_width - chrome) / count).max(0.)
    }

    /// Narrow pane: drop button labels and extra toolbars.
    pub(crate) fn compact_pane(&self) -> bool {
        self.pane_width() < 660.
    }

    /// Very narrow pane: keep only the essentials on each row.
    pub(crate) fn tight_pane(&self) -> bool {
        self.pane_width() < 470.
    }

    fn tab(&self) -> &Tab {
        self.pane().tab()
    }

    fn tab_mut(&mut self) -> &mut Tab {
        self.pane_mut().tab_mut()
    }

    fn current_path(&self) -> String {
        self.pane().current_path()
    }

    fn refresh_visible(&mut self) {
        self.pane_mut().rebuild();
    }

    fn selected_entry(&self) -> Option<&EntryInfo> {
        self.pane().selected_entry()
    }

    fn selected_index(&self) -> Option<usize> {
        self.pane().selected_index()
    }

    fn clear_selection(&mut self) {
        let pane = self.pane_mut();
        pane.selection.clear();
        pane.anchor = None;
    }

    fn select_only(&mut self, index: usize) {
        let pane = self.pane_mut();
        if let Some(entry) = pane.visible.get(index) {
            pane.selection = vec![entry.path.clone()];
            pane.anchor = Some(index);
        }
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        let pane = self.pane_mut();
        if pane.visible.is_empty() {
            return;
        }
        pane.selection = pane
            .visible
            .iter()
            .map(|entry| entry.path.clone())
            .collect();
        pane.anchor = Some(0);
        cx.notify();
    }

    fn select_click(&mut self, index: usize, path: String, modifiers: gpui::Modifiers) {
        let pane = self.pane_mut();
        if modifiers.shift {
            let anchor = pane.anchor.unwrap_or(index);
            let (start, end) = if anchor <= index {
                (anchor, index)
            } else {
                (index, anchor)
            };
            let end = end.min(pane.visible.len().saturating_sub(1));
            if start > end {
                return;
            }
            let mut paths: Vec<String> = pane.visible[start..=end]
                .iter()
                .map(|entry| entry.path.clone())
                .collect();
            if let Some(position) = paths.iter().position(|selected| selected == &path) {
                let clicked = paths.remove(position);
                paths.push(clicked);
            }
            pane.selection = paths;
        } else if modifiers.control || modifiers.platform {
            if let Some(position) = pane.selection.iter().position(|selected| selected == &path) {
                pane.selection.remove(position);
            } else {
                pane.selection.push(path);
            }
            pane.anchor = Some(index);
        } else {
            pane.selection = vec![path];
            pane.anchor = Some(index);
        }
    }

    fn navigate(&mut self, path: String, cx: &mut Context<Self>) {
        self.focus_pane();
        self.navigate_keep_page(path, cx);
    }

    /// Navigate without leaving the page, so a page that reads folders on its
    /// own (the analyzer, storage) keeps its view while it loads another path.
    pub(crate) fn navigate_keep_page(&mut self, path: String, cx: &mut Context<Self>) {
        self.stop_listing();
        if is_streamable_path(&path) {
            self.tab_mut().navigate_lazy(path.clone());
            self.after_navigation(cx);
            self.start_listing(path, cx);
            return;
        }
        self.tab_mut().navigate(path);
        self.after_navigation(cx);
    }

    /// Stop the streamed listing that may be filling the active tab.
    fn stop_listing(&mut self) {
        if let Some(cancel) = self.listing_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.listing_generation = self.listing_generation.wrapping_add(1);
        self.listing_task = None;
    }

    /// Paint the first batch of the folder on the UI thread, so an ordinary
    /// folder is complete in the same frame as the navigation with no empty
    /// flash. A huge folder then streams the rest on a worker thread, and a
    /// navigation away simply drops the remaining batches.
    fn start_listing(&mut self, path: String, cx: &mut Context<Self>) {
        self.listing_generation = self.listing_generation.wrapping_add(1);
        let generation = self.listing_generation;
        let first = match dfe_vfs::local::list_first_batch(&path, 512) {
            Ok(batch) => batch,
            Err(error) => {
                let pane = self.pane_mut();
                if let Some(tab) = pane.tabs.get_mut(pane.active) {
                    tab.error = Some(error.to_string());
                }
                self.refresh_visible();
                cx.notify();
                return;
            }
        };
        let skip = first.entries.len();
        let done = first.done;
        {
            let pane = self.pane_mut();
            if let Some(tab) = pane.tabs.get_mut(pane.active) {
                if let Some(listing) = &mut tab.listing {
                    listing.entries.extend(first.entries);
                    listing.read_errors += first.read_errors;
                }
            }
        }
        self.refresh_visible();
        cx.notify();
        if done {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.listing_cancel = Some(cancel.clone());
        self.listing_task = Some(cx.spawn(async move |this, cx| {
            let (sender, receiver) = std::sync::mpsc::channel::<dfe_vfs::local::ListingBatch>();
            let worker_cancel = cancel.clone();
            let worker_path = path.clone();
            let error_sender = sender.clone();
            let error_path = path.clone();
            let worker = cx.background_spawn(async move {
                let mut skip = skip;
                let result = dfe_vfs::local::list_streaming(&worker_path, 512, |mut batch| {
                    if worker_cancel.load(Ordering::Relaxed) {
                        return false;
                    }
                    // The first batch was already painted on the UI thread.
                    if skip > 0 {
                        if skip >= batch.entries.len() {
                            skip -= batch.entries.len();
                            batch.entries.clear();
                        } else {
                            batch.entries.drain(..skip);
                            skip = 0;
                        }
                    }
                    sender.send(batch).is_ok()
                });
                if let Err(error) = result {
                    let _ = error_sender.send(dfe_vfs::local::ListingBatch {
                        path: error_path,
                        entries: Vec::new(),
                        read_errors: 0,
                        done: true,
                        error: Some(error.to_string()),
                    });
                }
            });
            let mut last_paint = Instant::now();
            loop {
                let mut disconnected = false;
                loop {
                    match receiver.try_recv() {
                        Ok(batch) => {
                            let done = batch.done;
                            let painted = this
                                .update(cx, |this, cx| {
                                    if this.listing_generation != generation {
                                        return false;
                                    }
                                    let pane = this.pane_mut();
                                    if let Some(tab) = pane.tabs.get_mut(pane.active) {
                                        if let Some(listing) = &mut tab.listing {
                                            listing.entries.extend(batch.entries);
                                            listing.read_errors += batch.read_errors;
                                        }
                                        if let Some(error) = batch.error {
                                            tab.error = Some(error);
                                        }
                                    }
                                    if done || last_paint.elapsed() >= Duration::from_millis(100) {
                                        this.refresh_visible();
                                        last_paint = Instant::now();
                                        cx.notify();
                                    }
                                    true
                                })
                                .unwrap_or(false);
                            if !painted {
                                disconnected = true;
                                break;
                            }
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }
                if disconnected {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
            }
            let _ = worker.await;
        }));
    }

    /// Make sure the focused pane belongs to the explorer page before it acts.
    fn focus_pane(&mut self) {
        if self.page != AppPage::Explorer {
            self.page = AppPage::Explorer;
            self.remember_tab_page(AppPage::Explorer);
        }
    }

    /// Store the shown page on the active tab, so each tab keeps its own page.
    pub(crate) fn remember_tab_page(&mut self, page: AppPage) {
        let pane_index = self.active_pane.min(self.panes.len().saturating_sub(1));
        if let Some(pane) = self.panes.get_mut(pane_index)
            && let Some(tab) = pane.tabs.get_mut(pane.active)
        {
            tab.page = page;
        }
    }

    /// Show the active tab's page (after switching, closing or adding a tab).
    /// The tab title follows the path, the modal and scans belong to the page
    /// that opened them, and every page gets the hooks it needs to be usable.
    pub(crate) fn sync_page_from_active_tab(&mut self, cx: &mut Context<Self>) {
        let new_page = {
            let pane_index = self.active_pane.min(self.panes.len().saturating_sub(1));
            let pane = &mut self.panes[pane_index];
            match pane.tabs.get_mut(pane.active) {
                Some(tab) => {
                    tab.refresh_title();
                    tab.page
                }
                None => AppPage::Explorer,
            }
        };
        let old_page = self.page;
        self.page = new_page;
        if self.scan_open {
            self.close_disk_usage(cx);
        }
        if old_page == AppPage::Settings && new_page != AppPage::Settings {
            self.nearby_page_closed(cx);
        }
        if new_page == AppPage::Settings {
            self.nearby_page_opened(cx);
        }
        match new_page {
            AppPage::DiskAnalyzer => {
                self.start_scan(cx);
                self.start_junk_scan(cx);
            }
            AppPage::Storage => {
                self.start_scan(cx);
                self.start_health_scan(cx);
            }
            AppPage::Dashboard => {
                self.ensure_apps(cx);
                self.start_junk_scan(cx);
                self.start_health_scan(cx);
            }
            AppPage::JunkCleaner => self.start_junk_scan(cx),
            AppPage::Uninstaller => self.ensure_apps(cx),
            _ => self.cancel_scan(),
        }
        cx.notify();
    }

    /// Restore the view, sort, grouping and hidden setting last used in this
    /// folder, so every folder remembers how it was laid out.
    fn apply_folder_layout(&mut self) {
        let path = self.current_path();
        let Some(layout) = self.settings.layout_for(&path).cloned() else {
            return;
        };
        let pane = self.pane_mut();
        if let Some(view) = layout.view.as_deref().and_then(ViewMode::from_key) {
            pane.view = view;
        }
        if let Some(key) = layout.sort_key.as_deref().and_then(SortKey::from_key) {
            pane.sort_key = key;
        }
        if let Some(dir) = layout.sort_dir.filter(|dir| *dir != 0) {
            pane.sort_dir = dir;
        }
        if let Some(group) = layout.group_by.as_deref() {
            pane.group_by = GroupBy::from_key(group);
        }
        if let Some(hidden) = layout.show_hidden {
            pane.show_hidden = hidden;
        }
        if let Some(columns) = layout.columns.as_ref() {
            pane.detail_columns = columns
                .iter()
                .filter_map(|key| Column::from_key(key))
                .collect();
        }
    }

    /// Save the focused folder's layout after any view, sort or grouping change.
    fn remember_layout(&mut self) {
        let path = self.current_path();
        let pane = self.pane();
        let layout = dfe_vfs::settings::FolderLayout {
            view: Some(pane.view.key().to_string()),
            sort_key: Some(pane.sort_key.key().to_string()),
            sort_dir: Some(pane.sort_dir),
            group_by: Some(pane.group_by.key().to_string()),
            show_hidden: Some(pane.show_hidden),
            columns: Some(
                pane.detail_columns
                    .iter()
                    .map(|column| column.key().to_string())
                    .collect(),
            ),
        };
        self.settings.set_layout(&path, layout);
        dfe_vfs::settings::save(&self.settings);
    }

    /// Snapshot every open tab into a saveable session.
    pub(crate) fn session_snapshot(&self) -> dfe_vfs::settings::SavedSession {
        let saved = |pane: &Pane| -> (Vec<dfe_vfs::settings::SavedTab>, usize) {
            (pane.tabs.iter().map(Tab::to_saved).collect(), pane.active)
        };
        let (tabs, active) = saved(&self.panes[0]);
        let (secondary, secondary_active) = self.panes.get(1).map(saved).unwrap_or_default();
        dfe_vfs::settings::SavedSession {
            tabs,
            active,
            secondary,
            secondary_active,
            saved_at: 0,
        }
    }

    /// Write the live session to disk so the next launch opens the same tabs.
    pub(crate) fn save_session(&mut self) {
        if !self.persist_session {
            return;
        }
        let session = self.session_snapshot();
        self.settings.remember_session(session);
        dfe_vfs::settings::save(&self.settings);
    }

    /// Replace the open tabs with a saved session, loading every folder.
    pub(crate) fn restore_saved_session(
        &mut self,
        session: &dfe_vfs::settings::SavedSession,
        cx: &mut Context<Self>,
    ) {
        let build = |saved: &[dfe_vfs::settings::SavedTab], active: usize| -> Option<Pane> {
            let tabs: Vec<Tab> = saved
                .iter()
                .map(|saved| {
                    let mut tab = Tab::from_saved(saved);
                    let _ = tab.load();
                    tab
                })
                .collect();
            if tabs.is_empty() {
                None
            } else {
                Some(Pane::from_tabs(tabs, active))
            }
        };
        let mut panes = Vec::new();
        if let Some(primary) = build(&session.tabs, session.active) {
            panes.push(primary);
        }
        if !panes.is_empty() {
            if let Some(secondary) = build(&session.secondary, session.secondary_active) {
                panes.push(secondary);
            }
        }
        if panes.is_empty() {
            return;
        }
        self.panes = panes;
        self.active_pane = 0;
        self.compare = None;
        self.sessions_open = false;
        for index in 0..self.panes.len() {
            self.active_pane = index;
            self.apply_folder_layout();
            self.refresh_visible();
        }
        self.active_pane = 0;
        self.sync_page_from_active_tab(cx);
        self.notice = Some("Session restored".to_string());
        self.save_session();
        cx.notify();
    }

    /// Undo the last file batch (organizer, bulk rename) and keep it for redo.
    pub(crate) fn undo_file_batch(&mut self, cx: &mut Context<Self>) {
        if self.organizer_task.is_some() {
            return;
        }
        let journal = dfe_vfs::organize::last_journal();
        self.organizer_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_spawn(async { dfe_vfs::organize::undo_last() })
                .await;
            this.update(cx, |this, cx| {
                this.organizer_task = None;
                match outcome {
                    Some(outcome) => {
                        if let Some(journal) = journal {
                            this.redo_moves = Some(dfe_vfs::organize::net_pairs(&journal));
                        }
                        this.notice = Some(outcome.summary());
                        this.reload_tabs();
                    }
                    None => this.notice = Some("Nothing to undo".to_string()),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Put back the batch the last undo removed.
    pub(crate) fn redo_file_batch(&mut self, cx: &mut Context<Self>) {
        let Some(pairs) = self.redo_moves.take() else {
            self.notice = Some("Nothing to redo".to_string());
            cx.notify();
            return;
        };
        let outcome = dfe_vfs::organize::apply_moves(&pairs);
        self.notice = Some(outcome.summary());
        self.reload_tabs();
        cx.notify();
    }

    /// Reload every tab's listing and repaint, after files changed on disk.
    pub(crate) fn reload_tabs(&mut self) {
        self.stop_listing();
        for pane in &mut self.panes {
            for tab in &mut pane.tabs {
                let _ = tab.load();
            }
        }
        self.refresh_visible();
    }

    fn after_navigation(&mut self, cx: &mut Context<Self>) {
        self.apply_folder_layout();
        {
            let pane = self.pane_mut();
            pane.selection.clear();
            pane.anchor = None;
            pane.filter.clear();
            pane.filter_editing = false;
            pane.quick_filter = QuickFilter::All;
            pane.path_editing = false;
            pane.path_selected = false;
            // A new folder starts at the top; keeping the old offset can leave a
            // shorter listing scrolled past its end and looking empty.
            pane.scroll = UniformListScrollHandle::new();
        }
        // Card previews belong to the folder that was left.
        self.thumbnails.clear();
        self.thumbnail_failed.clear();
        self.sort_menu_open = false;
        self.view_menu_open = false;
        self.notice = None;
        if self.page == AppPage::DiskAnalyzer {
            // The analyzer remembers its own folder for the sidebar.
            self.analyzer_path = Some(self.current_path());
        }
        self.refresh_visible();
        // A page that reads the folder on its own follows the new path.
        if matches!(self.page, AppPage::DiskAnalyzer | AppPage::Storage) {
            self.start_scan(cx);
        }
        self.save_session();
        cx.notify();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        self.stop_listing();
        self.tab_mut().back();
        self.after_navigation(cx);
    }

    fn forward(&mut self, cx: &mut Context<Self>) {
        self.stop_listing();
        self.tab_mut().forward();
        self.after_navigation(cx);
    }

    fn up(&mut self, cx: &mut Context<Self>) {
        self.stop_listing();
        self.tab_mut().up();
        self.after_navigation(cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let _ = self.tab_mut().load();
        // Like Explorer's refresh: re-read the folder and start again from the
        // top instead of keeping the old scroll offset.
        self.pane_mut().scroll = UniformListScrollHandle::new();
        self.refresh_visible();
        cx.notify();
    }

    fn new_tab(&mut self, cx: &mut Context<Self>) {
        let path = self.current_path();
        let mut tab = Tab::new(path);
        let _ = tab.load();
        let pane = self.pane_mut();
        pane.tabs.push(tab);
        pane.active = pane.tabs.len() - 1;
        pane.scroll = UniformListScrollHandle::new();
        pane.selection.clear();
        pane.anchor = None;
        self.refresh_visible();
        self.sync_page_from_active_tab(cx);
        self.save_session();
        cx.notify();
    }

    fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        let pane = self.pane_mut();
        if pane.tabs.len() <= 1 || index >= pane.tabs.len() {
            return;
        }
        pane.tabs.remove(index);
        if index < pane.active {
            pane.active -= 1;
        } else if pane.active >= pane.tabs.len() {
            pane.active = pane.tabs.len() - 1;
        }
        pane.scroll = UniformListScrollHandle::new();
        pane.selection.clear();
        pane.anchor = None;
        self.refresh_visible();
        self.sync_page_from_active_tab(cx);
        self.save_session();
        cx.notify();
    }

    fn activate_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if self
            .tab_drag_guard
            .is_some_and(|at| at.elapsed() < Duration::from_millis(250))
        {
            return;
        }
        if index >= self.pane().tabs.len() {
            return;
        }
        {
            let pane = self.pane_mut();
            pane.active = index;
            pane.scroll = UniformListScrollHandle::new();
            pane.selection.clear();
            pane.anchor = None;
        }
        self.sync_page_from_active_tab(cx);
        self.apply_folder_layout();
        self.refresh_visible();
        self.save_session();
        cx.notify();
    }

    fn cycle_tab(&mut self, delta: isize, cx: &mut Context<Self>) {
        let pane = self.pane();
        if pane.tabs.len() <= 1 {
            return;
        }
        let len = pane.tabs.len() as isize;
        let next = (pane.active as isize + delta).rem_euclid(len) as usize;
        self.activate_tab(next, cx);
    }

    /// Nearest display row for an entry, so keyboard moves keep the selected
    /// row in view even when group headings sit above it.
    fn scroll_to_entry(&mut self, entry_index: usize) {
        let pane = self.pane_mut();
        let row = crate::state::row_of_entry(&pane.rows, entry_index).unwrap_or(entry_index);
        pane.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.pane().visible.len();
        if len == 0 {
            return;
        }
        let next = match self.selected_index() {
            Some(index) => (index as isize + delta).clamp(0, len as isize - 1) as usize,
            None => {
                if delta >= 0 {
                    0
                } else {
                    len - 1
                }
            }
        };
        self.select_only(next);
        self.scroll_to_entry(next);
        cx.notify();
    }

    fn select_edge(&mut self, first: bool, cx: &mut Context<Self>) {
        let len = self.pane().visible.len();
        if len == 0 {
            return;
        }
        let index = if first { 0 } else { len - 1 };
        self.select_only(index);
        self.scroll_to_entry(index);
        cx.notify();
    }

    fn jump_to_letter(&mut self, needle: &str, cx: &mut Context<Self>) {
        let len = self.pane().visible.len();
        if len == 0 {
            return;
        }
        let needle = needle.to_lowercase();
        let start = self.selected_index().map(|index| index + 1).unwrap_or(0);
        let found = {
            let pane = self.pane();
            (0..len)
                .map(|offset| (start + offset) % len)
                .find(|&index| pane.visible[index].name.to_lowercase().starts_with(&needle))
        };
        if let Some(index) = found {
            self.select_only(index);
            self.scroll_to_entry(index);
            cx.notify();
        }
    }

    fn open_entry(&mut self, entry: EntryInfo, cx: &mut Context<Self>) {
        if self.install_monitor_pick.is_some() {
            if entry.kind == EntryKind::Directory {
                self.navigate(entry.path, cx);
            } else if self.install_monitor_pick == Some(InstallMonitorPick::ExportFolder) {
                self.notice = Some("Choose a folder, then click Export here".to_string());
                cx.notify();
            } else if self.install_monitor_pick_accepts(&entry.path) {
                self.confirm_install_monitor_pick_with(entry.path, cx);
            } else {
                self.notice = Some(
                    match self.install_monitor_pick {
                        Some(InstallMonitorPick::Installer) => "Choose a .exe or .msi file",
                        _ => "Choose a .prunetraces file",
                    }
                    .to_string(),
                );
                cx.notify();
            }
            return;
        }
        if dfe_vfs::is_inside_recycle(&entry.path) {
            self.open_recycled(entry, cx);
            return;
        }
        if dfe_vfs::is_remote_path(&entry.path) {
            if entry.kind == EntryKind::Directory {
                self.navigate(entry.path, cx);
            } else {
                match dfe_vfs::materialize_remote(&entry.path) {
                    Ok(target) => open_path(&target.to_string_lossy()),
                    Err(error) => self.notice = Some(format!("Could not fetch the file: {error}")),
                }
                cx.notify();
            }
            return;
        }
        if entry.kind == EntryKind::Directory || dfe_vfs::is_archive_file(&entry.path) {
            self.navigate(entry.path, cx);
        } else {
            let extension = entry
                .extension
                .as_deref()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if dfe_vfs::is_media_file(std::path::Path::new(&entry.path))
                && self.settings.uses_builtin_media_player(&extension)
            {
                self.open_media_file(entry.path, cx);
                cx.notify();
                return;
            }
            match dfe_vfs::archive::materialize(&entry.path) {
                Ok(target) => open_path(&target.to_string_lossy()),
                Err(error) => self.notice = Some(format!("Could not open the file: {error}")),
            }
            cx.notify();
        }
    }

    /// The Recycle Bin has its own restore and purge instead of file edits.
    fn read_only_here(&mut self, cx: &mut Context<Self>) -> bool {
        if self.recycle_view() {
            self.notice = Some("Restore or delete items in the Recycle Bin".to_string());
            cx.notify();
            true
        } else {
            false
        }
    }

    fn open_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(index) = self.selected_index() {
            let entry = self.pane().visible[index].clone();
            self.open_entry(entry, cx);
        }
    }

    /// Switch the focused pane's view and remember it for this folder.
    fn set_view(&mut self, view: ViewMode) {
        self.pane_mut().view = view;
        self.refresh_visible();
        self.remember_layout();
    }

    fn set_group(&mut self, group: GroupBy) {
        self.pane_mut().group_by = group;
        self.refresh_visible();
        self.remember_layout();
    }

    fn toggle_sort(&mut self, key: SortKey) {
        let pane = self.pane_mut();
        if pane.sort_key == key {
            pane.sort_dir = -pane.sort_dir;
        } else {
            pane.sort_key = key;
            pane.sort_dir = 1;
        }
        self.refresh_visible();
        self.remember_layout();
    }

    fn choose_sort(&mut self, key: SortKey, cx: &mut Context<Self>) {
        {
            let pane = self.pane_mut();
            if pane.sort_key == key {
                pane.sort_dir = -pane.sort_dir;
            } else {
                pane.sort_key = key;
                pane.sort_dir = 1;
            }
        }
        self.sort_menu_open = false;
        self.view_menu_open = false;
        self.refresh_visible();
        self.remember_layout();
        cx.notify();
    }

    fn sort_label(&self) -> &'static str {
        self.pane().sort_key.label()
    }

    fn copy_path(&mut self, path: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(path.clone()));
        self.notice = Some(format!("Copied {}", path));
        cx.notify();
    }

    fn begin_rename(&mut self, cx: &mut Context<Self>) {
        if self.read_only_here(cx) {
            return;
        }
        if self.pane().selection.len() > 1 {
            self.open_bulk_rename(cx);
            return;
        }
        let Some(entry) = self.selected_entry().cloned() else {
            return;
        };
        self.name_edit = Some(NameEdit {
            path: entry.path,
            draft: entry.name,
        });
        self.sort_menu_open = false;
        self.view_menu_open = false;
        let pane = self.pane_mut();
        pane.path_editing = false;
        pane.filter_editing = false;
        cx.notify();
    }

    fn commit_name_edit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.name_edit.take() else {
            return;
        };
        let draft = edit.draft.trim().to_string();
        if draft.is_empty() || draft.contains(['\\', '/']) {
            self.notice = Some("That name can't be used".to_string());
            cx.notify();
            return;
        }
        if dfe_vfs::is_inside_archive(&edit.path) {
            let Some((archive, from)) = dfe_vfs::archive::split_archive_path(&edit.path) else {
                cx.notify();
                return;
            };
            let to = match from.rsplit_once('/') {
                Some((parent, _)) => format!("{parent}/{draft}"),
                None => draft.clone(),
            };
            let target = dfe_vfs::archive::join_archive_path(&archive, &to);
            self.archive_edit_changes(
                vec![dfe_vfs::ArchiveChange::Rename { from, to }],
                "Renaming in the archive…",
                Some(target),
                cx,
            );
            return;
        }
        if dfe_vfs::is_remote_path(&edit.path) {
            match dfe_vfs::remote::rename_path(&edit.path, &draft) {
                Ok(()) => {
                    let _ = self.tab_mut().load();
                    self.refresh_visible();
                    self.notice = Some(format!("Renamed to {draft}"));
                }
                Err(error) => {
                    self.notice = Some(format!("Rename failed: {error}"));
                }
            }
            cx.notify();
            return;
        }
        let old = std::path::Path::new(&edit.path);
        let Some(parent) = old.parent() else {
            cx.notify();
            return;
        };
        let target = parent.join(&draft);
        if target != old {
            match std::fs::rename(old, &target) {
                Ok(()) => {
                    let pane = self.pane_mut();
                    pane.selection = vec![target.to_string_lossy().to_string()];
                    pane.anchor = None;
                    self.scan_cache.clear();
                    self.notice = Some(format!("Renamed to {draft}"));
                }
                Err(error) => {
                    self.notice = Some(format!("Rename failed: {error}"));
                }
            }
        }
        let _ = self.tab_mut().load();
        self.refresh_visible();
        cx.notify();
    }

    fn new_folder(&mut self, cx: &mut Context<Self>) {
        if self.read_only_here(cx) {
            return;
        }
        if dfe_vfs::is_inside_archive(&self.current_path()) {
            let Some((archive, inner)) = dfe_vfs::archive::split_archive_path(&self.current_path())
            else {
                cx.notify();
                return;
            };
            let name = self.unique_inner_name("New folder", true);
            let entry = if inner.is_empty() {
                name
            } else {
                format!("{inner}/{name}")
            };
            let select = dfe_vfs::archive::join_archive_path(&archive, &entry);
            self.archive_edit_changes(
                vec![dfe_vfs::ArchiveChange::CreateFolder { inner: entry }],
                "Adding a folder to the archive…",
                Some(select),
                cx,
            );
            return;
        }
        let base = self.current_path();
        if dfe_vfs::is_remote_path(&base) {
            let mut name = "New folder".to_string();
            let mut index = 2;
            while self
                .pane()
                .visible
                .iter()
                .any(|entry| entry.name.eq_ignore_ascii_case(&name))
            {
                name = format!("New folder {index}");
                index += 1;
            }
            match dfe_vfs::remote::make_dir(&base, &name) {
                Ok(()) => {
                    let _ = self.tab_mut().load();
                    self.refresh_visible();
                    self.notice = Some("Folder created".to_string());
                }
                Err(error) => {
                    self.notice = Some(format!("Could not create folder: {error}"));
                }
            }
            cx.notify();
            return;
        }
        let root = std::path::Path::new(&base);
        let mut name = "New folder".to_string();
        let mut index = 2;
        while root.join(&name).exists() {
            name = format!("New folder {index}");
            index += 1;
        }
        let path = root.join(&name);
        match std::fs::create_dir(&path) {
            Ok(()) => {
                let _ = self.tab_mut().load();
                self.refresh_visible();
                self.scan_cache.clear();
                let path = path.to_string_lossy().to_string();
                let pane = self.pane_mut();
                pane.selection = vec![path.clone()];
                pane.anchor = None;
                self.name_edit = Some(NameEdit { path, draft: name });
                self.notice = Some("Folder created".to_string());
            }
            Err(error) => {
                self.notice = Some(format!("Could not create folder: {error}"));
            }
        }
        cx.notify();
    }

    fn new_file(&mut self, cx: &mut Context<Self>) {
        self.new_file_with("New file", "txt", b"", cx);
    }

    fn new_file_with(
        &mut self,
        base_name: &str,
        extension: &str,
        contents: &[u8],
        cx: &mut Context<Self>,
    ) {
        if self.read_only_here(cx) {
            return;
        }
        if dfe_vfs::is_inside_archive(&self.current_path()) {
            let Some((archive, inner)) = dfe_vfs::archive::split_archive_path(&self.current_path())
            else {
                cx.notify();
                return;
            };
            let wanted = format!("{base_name}.{extension}");
            let name = self.unique_inner_name(&wanted, false);
            let entry = if inner.is_empty() {
                name
            } else {
                format!("{inner}/{name}")
            };
            let select = dfe_vfs::archive::join_archive_path(&archive, &entry);
            self.archive_edit_changes(
                vec![dfe_vfs::ArchiveChange::Write {
                    inner: entry,
                    bytes: contents.to_vec(),
                }],
                "Writing into the archive…",
                Some(select),
                cx,
            );
            return;
        }
        let base = self.current_path();
        let root = std::path::Path::new(&base);
        let mut name = format!("{base_name}.{extension}");
        let mut index = 2;
        if dfe_vfs::is_remote_path(&base) {
            while self
                .pane()
                .visible
                .iter()
                .any(|entry| entry.name.eq_ignore_ascii_case(&name))
            {
                name = format!("{base_name} {index}.{extension}");
                index += 1;
            }
            let staging = std::env::temp_dir().join("rustex").join("upload");
            let _ = std::fs::create_dir_all(&staging);
            let local = staging.join(&name);
            let outcome = std::fs::write(&local, contents)
                .map_err(|error| error.to_string())
                .and_then(|_| dfe_vfs::remote::upload_local(&local, &base));
            let _ = std::fs::remove_file(&local);
            match outcome {
                Ok(()) => {
                    let _ = self.tab_mut().load();
                    self.refresh_visible();
                    self.notice = Some("File created".to_string());
                }
                Err(error) => {
                    self.notice = Some(format!("Could not create file: {error}"));
                }
            }
            cx.notify();
            return;
        }
        while root.join(&name).exists() {
            name = format!("{base_name} {index}.{extension}");
            index += 1;
        }
        let path = root.join(&name);
        match std::fs::write(&path, contents) {
            Ok(()) => {
                let _ = self.tab_mut().load();
                self.refresh_visible();
                self.scan_cache.clear();
                let path = path.to_string_lossy().to_string();
                let pane = self.pane_mut();
                pane.selection = vec![path.clone()];
                pane.anchor = None;
                self.name_edit = Some(NameEdit { path, draft: name });
                self.notice = Some("File created".to_string());
            }
            Err(error) => {
                self.notice = Some(format!("Could not create file: {error}"));
            }
        }
        cx.notify();
    }

    fn delete_selected(&mut self, cx: &mut Context<Self>) {
        if self.recycle_view() {
            self.request_purge_selection(cx);
            return;
        }
        if self.read_only_here(cx) {
            return;
        }
        if self.pane().selection.is_empty() {
            return;
        }
        if dfe_vfs::is_inside_archive(&self.current_path()) {
            let Some((archive, _)) = dfe_vfs::archive::split_archive_path(&self.current_path())
            else {
                return;
            };
            let changes: Vec<dfe_vfs::ArchiveChange> = self
                .pane()
                .selection
                .iter()
                .filter_map(|path| {
                    let (entry_archive, inner) = dfe_vfs::archive::split_archive_path(path)?;
                    if !same_path(&entry_archive, &archive) || inner.is_empty() {
                        return None;
                    }
                    Some(dfe_vfs::ArchiveChange::Delete { inner })
                })
                .collect();
            if changes.is_empty() {
                self.notice = Some("Nothing to remove from this archive".to_string());
                cx.notify();
                return;
            }
            self.pane_mut().selection.clear();
            self.pane_mut().anchor = None;
            self.archive_edit_changes(changes, "Removing from the archive…", None, cx);
            return;
        }
        if dfe_vfs::is_remote_path(&self.current_path()) {
            let paths = self.pane().selection.clone();
            let mut deleted = 0;
            let mut failed = 0;
            let mut first_error = None;
            for path in &paths {
                let is_dir = self
                    .pane()
                    .visible
                    .iter()
                    .find(|entry| &entry.path == path)
                    .is_some_and(|entry| entry.kind == EntryKind::Directory);
                match dfe_vfs::remote::delete_path(path, is_dir) {
                    Ok(()) => deleted += 1,
                    Err(error) => {
                        failed += 1;
                        if first_error.is_none() {
                            first_error = Some(error.to_string());
                        }
                    }
                }
            }
            let _ = self.tab_mut().load();
            self.refresh_visible();
            self.clear_selection();
            self.notice = Some(if failed == 0 {
                format!("Deleted {deleted} item(s)")
            } else {
                format!(
                    "Deleted {deleted}, {failed} failed: {}",
                    first_error.unwrap_or_default()
                )
            });
            cx.notify();
            return;
        }
        let index = self.selected_index().unwrap_or(0);
        let paths = self.pane().selection.clone();
        let mut recycled = 0;
        let mut deleted = 0;
        let mut failed = 0;
        let mut first_error = None;
        for path in &paths {
            match trash_or_delete(path) {
                Ok(true) => recycled += 1,
                Ok(false) => deleted += 1,
                Err(error) => {
                    failed += 1;
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        self.scan_cache.clear();
        let _ = self.tab_mut().load();
        self.refresh_visible();
        let left = self.pane().visible.len();
        if left == 0 {
            self.clear_selection();
        } else {
            let next = index.min(left - 1);
            self.select_only(next);
        }
        let mut summary = Vec::new();
        if recycled > 0 {
            summary.push(format!("Moved {recycled} item(s) to the Recycle Bin"));
        }
        if deleted > 0 {
            summary.push(format!("Deleted {deleted} item(s) permanently"));
        }
        let summary = summary.join(", ");
        self.notice = Some(if failed == 0 {
            summary
        } else if summary.is_empty() {
            format!("{failed} failed: {}", first_error.unwrap_or_default())
        } else {
            format!(
                "{summary}, {failed} failed: {}",
                first_error.unwrap_or_default()
            )
        });
        cx.notify();
    }

    fn empty_action(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if !self.pane().filter.is_empty() {
            ui::pill_button("empty-clear-search", "Clear search", icons::X)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.pane_mut().filter.clear();
                    this.refresh_visible();
                    cx.notify();
                }))
                .into_any_element()
        } else if self.recycle_view() {
            // Nothing to create here: the Recycle Bin only restores and deletes.
            div().into_any_element()
        } else {
            ui::pill_button("empty-new-folder", "New folder", icons::PLUS)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.new_folder(cx)))
                .into_any_element()
        }
    }

    fn copy_selection(&mut self, cut: bool, cx: &mut Context<Self>) {
        if self.read_only_here(cx) {
            return;
        }
        if dfe_vfs::is_inside_archive(&self.current_path()) {
            self.notice = Some("Use \"Extract here\" to copy files out of an archive".to_string());
            cx.notify();
            return;
        }
        if self.pane().selection.is_empty() {
            return;
        }
        let paths = self.pane().selection.clone();
        let mode = if cut {
            FileClipboardMode::Cut
        } else {
            FileClipboardMode::Copy
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(paths.join("\n")));
        self.file_clipboard = Some(FileClipboard {
            paths: paths.clone(),
            mode,
        });
        self.notice = Some(format!(
            "{} {} item(s)",
            if cut { "Cut" } else { "Copied" },
            paths.len()
        ));
        cx.notify();
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        if self.read_only_here(cx) {
            return;
        }
        if self.transfer.is_some() {
            self.notice = Some("A file transfer is already running".to_string());
            cx.notify();
            return;
        }
        let Some(clipboard) = self.file_clipboard.clone() else {
            self.notice = Some("Nothing to paste".to_string());
            cx.notify();
            return;
        };
        if dfe_vfs::is_inside_archive(&self.current_path()) {
            if clipboard.mode == FileClipboardMode::Cut {
                self.notice =
                    Some("Cut into an archive isn't supported - copy instead".to_string());
                cx.notify();
                return;
            }
            let Some((_, inner)) = dfe_vfs::archive::split_archive_path(&self.current_path())
            else {
                return;
            };
            let mut changes = Vec::new();
            for source in &clipboard.paths {
                if dfe_vfs::is_inside_archive(source) {
                    self.notice =
                        Some("Extract the files before adding them to another archive".to_string());
                    cx.notify();
                    return;
                }
                let path = PathBuf::from(source);
                if !path.exists() {
                    self.notice = Some(format!("Not found: {source}"));
                    cx.notify();
                    return;
                }
                let Some(name) = path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                else {
                    continue;
                };
                let name = self.unique_inner_name(&name, path.is_dir());
                let entry = if inner.is_empty() {
                    name
                } else {
                    format!("{inner}/{name}")
                };
                changes.push(dfe_vfs::ArchiveChange::Add {
                    source: path,
                    inner: entry,
                });
            }
            if changes.is_empty() {
                self.notice = Some("Nothing to add to the archive".to_string());
                cx.notify();
                return;
            }
            self.archive_edit_changes(changes, "Adding to the archive…", None, cx);
            return;
        }
        let target_dir = PathBuf::from(self.current_path());
        if dfe_vfs::is_remote_path(&self.current_path()) {
            if clipboard
                .paths
                .iter()
                .any(|path| dfe_vfs::is_remote_path(path))
            {
                self.notice = Some("Copying between servers is not supported".to_string());
                cx.notify();
                return;
            }
            let sources = clipboard.paths.clone();
            let target = self.current_path();
            let count = sources.len();
            self.notice = Some(format!("Uploading {count} item(s)…"));
            self.transfer_task = Some(cx.spawn(async move |this, cx| {
                let result = cx
                    .background_spawn(async move {
                        let mut done = 0usize;
                        let mut failed = 0usize;
                        for source in &sources {
                            match dfe_vfs::remote::upload_local(Path::new(source), &target) {
                                Ok(()) => done += 1,
                                Err(_) => failed += 1,
                            }
                        }
                        (done, failed)
                    })
                    .await;
                let (done, failed) = result;
                this.update(cx, |this, cx| {
                    this.transfer_task = None;
                    this.notice = Some(if failed == 0 {
                        format!("Uploaded {done} item(s)")
                    } else {
                        format!("Uploaded {done}, {failed} failed")
                    });
                    let _ = this.tab_mut().load();
                    this.refresh_visible();
                    cx.notify();
                })
                .ok();
            }));
            cx.notify();
            return;
        }
        if clipboard.mode == FileClipboardMode::Cut
            && clipboard.paths.len() == 1
            && Path::new(&clipboard.paths[0]).parent() == Some(target_dir.as_path())
        {
            self.notice = Some("Already in this folder".to_string());
            cx.notify();
            return;
        }

        let mode = clipboard.mode;
        let sources = clipboard.paths.clone();
        // An existing target needs a decision before anything is written.
        let conflicts: Vec<(String, String)> = sources
            .iter()
            .filter_map(|source| {
                let path = Path::new(source);
                let name = path.file_name()?.to_str()?.to_string();
                target_dir
                    .join(&name)
                    .exists()
                    .then(|| (source.clone(), name))
            })
            .collect();
        if !conflicts.is_empty() {
            self.conflict = Some(ConflictPrompt {
                destination: target_dir.to_string_lossy().to_string(),
                mode,
                sources,
                items: conflicts
                    .into_iter()
                    .map(|(source, name)| ConflictItem {
                        source,
                        name,
                        choice: ConflictChoice::Replace,
                    })
                    .collect(),
            });
            cx.notify();
            return;
        }
        self.start_file_transfer(target_dir, mode, sources, HashMap::new(), cx);
    }

    /// Copy or move `sources` into `target_dir`. `decisions` names what to do
    /// with a source whose target already exists.
    pub(crate) fn start_file_transfer(
        &mut self,
        target_dir: PathBuf,
        mode: FileClipboardMode,
        sources: Vec<String>,
        decisions: HashMap<String, ConflictChoice>,
        cx: &mut Context<Self>,
    ) {
        let progress = TransferProgress::default();
        let ticker_progress = progress.clone();
        self.transfer = Some(TransferState {
            label: format!(
                "{} {} item(s)",
                if mode == FileClipboardMode::Cut {
                    "Moving"
                } else {
                    "Copying"
                },
                sources.len()
            ),
            progress: progress.clone(),
        });

        self.transfer_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let mut done = 0u32;
                    let mut failed = 0u32;
                    let mut skipped = 0u32;
                    let mut cancelled = false;
                    for source in &sources {
                        if progress.cancelled.load(Ordering::Relaxed) {
                            cancelled = true;
                            break;
                        }
                        let source_path = Path::new(source);
                        let Some(name) = source_path.file_name().and_then(|name| name.to_str())
                        else {
                            failed += 1;
                            continue;
                        };
                        let target = match decisions.get(source) {
                            Some(ConflictChoice::Skip) => {
                                skipped += 1;
                                continue;
                            }
                            Some(ConflictChoice::Replace) => target_dir.join(name),
                            Some(ConflictChoice::KeepBoth) | None => {
                                unique_target(&target_dir, name, source_path.is_dir())
                            }
                        };
                        if target.exists() && remove_path(&target).is_err() {
                            failed += 1;
                            continue;
                        }
                        let outcome = match mode {
                            FileClipboardMode::Copy => {
                                copy_tree_journaled(source_path, &target, &progress)
                            }
                            FileClipboardMode::Cut => move_tree(source_path, &target, &progress),
                        };
                        match outcome {
                            Ok(outcome) if outcome.cancelled => {
                                cancelled = true;
                                let _ = remove_path(&target);
                                break;
                            }
                            Ok(_) => done += 1,
                            Err(_) => failed += 1,
                        }
                    }
                    progress.finished.store(true, Ordering::Relaxed);
                    (done, failed, skipped, cancelled)
                })
                .await;
            let (done, failed, skipped, cancelled) = result;
            this.update(cx, |this, cx| {
                this.transfer_task = None;
                this.transfer = None;
                this.notice = Some(if cancelled {
                    "Transfer cancelled".to_string()
                } else if failed == 0 && skipped == 0 {
                    format!("Pasted {done} item(s)")
                } else if failed == 0 {
                    format!("Pasted {done}, skipped {skipped}")
                } else {
                    format!("Pasted {done}, {failed} failed, {skipped} skipped")
                });
                if mode == FileClipboardMode::Cut && failed == 0 && !cancelled {
                    this.file_clipboard = None;
                }
                this.scan_cache.clear();
                for pane in &mut this.panes {
                    for tab in &mut pane.tabs {
                        let _ = tab.load();
                    }
                }
                this.refresh_visible();
                cx.notify();
            })
            .ok();
        }));

        self.transfer_ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let finished = ticker_progress.finished.load(Ordering::Relaxed);
                let keep = this
                    .update(cx, |this, cx| {
                        cx.notify();
                        if finished && this.transfer.is_none() {
                            this.transfer_ticker = None;
                        }
                        !finished
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn open_terminal(&mut self, cx: &mut Context<Self>) {
        if self.read_only_here(cx) {
            return;
        }
        if dfe_vfs::is_inside_archive(&self.current_path()) {
            self.notice = Some("Extract the archive to use a terminal here".to_string());
            cx.notify();
            return;
        }
        let path = self.current_path();
        open_terminal_at(&path);
        self.notice = Some(format!("Opened a terminal in {path}"));
        cx.notify();
    }

    /// Paint the last inventory at once, then read a fresh one off the UI
    /// thread. The Store package query alone can take seconds, and this runs
    /// again right after an administrator relaunch.
    fn ensure_apps(&mut self, cx: &mut Context<Self>) {
        if self.apps_loaded || self.apps_task.is_some() {
            return;
        }
        if let Some(cached) = cached_installed_apps() {
            self.apps = cached;
            self.apps_loaded = true;
            self.start_app_size_scan(cx);
            self.start_app_icon_scan(cx);
        }
        self.start_apps_scan(cx);
    }

    fn start_apps_scan(&mut self, cx: &mut Context<Self>) {
        if self.apps_task.is_some() {
            return;
        }
        self.apps_scanning = true;
        self.apps_task = Some(cx.spawn(async move |this, cx| {
            let apps = cx.background_spawn(async { installed_apps() }).await;
            this.update(cx, |this, cx| {
                this.apps = apps;
                this.apps_loaded = true;
                this.apps_scanning = false;
                this.apps_task = None;
                save_installed_apps(&this.apps);
                this.start_app_size_scan(cx);
                this.start_app_icon_scan(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    /// Extract real program icons in the background; rows pick them up when
    /// they arrive, so opening the page never waits on icon extraction.
    fn start_app_icon_scan(&mut self, cx: &mut Context<Self>) {
        if self.app_icons_task.is_some() {
            return;
        }
        let apps = self.apps.clone();
        self.app_icons_task = Some(cx.spawn(async move |this, cx| {
            let icons = cx
                .background_spawn(async move { dfe_vfs::app_icons(&apps) })
                .await;
            let mut ready: HashMap<String, Arc<RenderImage>> = HashMap::new();
            for (id, mut icon) in icons {
                // GPUI's RenderImage frames are straight-alpha BGRA; dfe_vfs
                // hands over straight-alpha RGBA, so swap red and blue here.
                for pixel in icon.rgba.chunks_exact_mut(4) {
                    pixel.swap(0, 2);
                }
                if let Some(buffer) = image::RgbaImage::from_raw(icon.width, icon.height, icon.rgba)
                {
                    let frame = image::Frame::new(buffer);
                    ready.insert(id, Arc::new(RenderImage::new(vec![frame])));
                }
            }
            this.update(cx, |this, cx| {
                this.app_icons.extend(ready);
                this.app_icons_task = None;
                cx.notify();
            })
            .ok();
        }));
    }

    /// Measure install folders in the background; rows pick the sizes up when
    /// they arrive.
    fn start_app_size_scan(&mut self, cx: &mut Context<Self>) {
        if self.app_sizes_task.is_some() {
            return;
        }
        let apps = self.apps.clone();
        self.app_sizes_task = Some(cx.spawn(async move |this, cx| {
            let sizes = cx
                .background_spawn(async move { dfe_vfs::measure_app_sizes(&apps) })
                .await;
            this.update(cx, |this, cx| {
                this.app_sizes = sizes.into_iter().collect();
                this.app_sizes_task = None;
                cx.notify();
            })
            .ok();
        }));
    }

    /// True for the brief moment after this window gains focus. The click
    /// that brings a window to the front must not also press a control.
    pub(crate) fn just_activated(&self) -> bool {
        self.activated_at.elapsed() < Duration::from_millis(350)
    }

    fn set_page(&mut self, page: AppPage, cx: &mut Context<Self>) {
        if self.install_monitor_pick.is_some() && page != AppPage::Explorer {
            self.install_monitor_pick = None;
            self.install_monitor_export_request = None;
            if page == AppPage::Uninstaller {
                self.install_monitor_open = true;
            }
        }
        let left_settings = self.page == AppPage::Settings && page != AppPage::Settings;
        self.page = page;
        self.remember_tab_page(page);
        // The tab strip names the sidebar item, not the folder behind it.
        self.tab_mut().refresh_title();
        if left_settings {
            self.nearby_page_closed(cx);
        }
        if page == AppPage::Settings {
            self.nearby_page_opened(cx);
        }
        self.apps_filter_editing = false;
        for pane in &mut self.panes {
            pane.filter_editing = false;
            pane.path_editing = false;
        }
        self.palette_open = false;
        self.sort_menu_open = false;
        self.view_menu_open = false;
        self.context_menu = None;
        self.quick_look = None;
        self.quick_look_task = None;
        if self.scan_open {
            self.close_disk_usage(cx);
        }
        if !matches!(page, AppPage::DiskAnalyzer | AppPage::Storage) {
            self.cancel_scan();
        }
        self.elevate_prompt = false;
        self.tree_filter_editing = false;
        if page != AppPage::DiskAnalyzer {
            self.tree_filter.clear();
        }
        self.junk_selected.clear();
        self.deep_armed = false;
        if page == AppPage::Uninstaller {
            self.ensure_apps(cx);
        }
        cx.notify();
    }

    pub(crate) fn refresh_apps(&mut self, cx: &mut Context<Self>) {
        self.app_selection.clear();
        self.app_active = None;
        self.start_apps_scan(cx);
        cx.notify();
    }

    fn filtered_apps(&self) -> Vec<InstalledApp> {
        let needle = self.apps_filter.trim().to_lowercase();
        self.apps
            .iter()
            .filter(|app| match self.apps_tab {
                AppsTab::Apps => !dfe_core::is_system_app(app),
                AppsTab::System => dfe_core::is_system_app(app),
                AppsTab::Startup => true,
            })
            .filter(|app| {
                if !needle.is_empty() && !app_matches(app, &needle) {
                    return false;
                }
                match self.apps_chip {
                    AppChip::All => true,
                    AppChip::Large => app.estimated_size.unwrap_or(0) >= 1024 * 1024 * 1024,
                    AppChip::User => app.scope == InstallScope::User,
                    AppChip::Machine => app.scope == InstallScope::Machine,
                }
            })
            .cloned()
            .collect()
    }

    fn move_app_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let apps = self.filtered_apps();
        if apps.is_empty() {
            return;
        }
        let current = self
            .app_active
            .as_ref()
            .and_then(|id| apps.iter().position(|app| &app.id == id));
        let next = match current {
            Some(index) => (index as isize + delta).clamp(0, apps.len() as isize - 1) as usize,
            None => {
                if delta >= 0 {
                    0
                } else {
                    apps.len() - 1
                }
            }
        };
        self.app_active = Some(apps[next].id.clone());
        cx.notify();
    }

    pub(crate) fn uninstall_ids(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        if self.app_task.is_some() {
            self.notice = Some("An uninstall is already running".to_string());
            cx.notify();
            return;
        }
        let targets: Vec<InstalledApp> = ids
            .iter()
            .filter_map(|id| self.apps.iter().find(|app| &app.id == id).cloned())
            .filter(|app| app.uninstall_command(true).is_some())
            .collect();
        let commands: Vec<String> = targets
            .iter()
            .filter_map(|app| app.uninstall_command(true))
            .collect();
        if commands.is_empty() {
            self.notice = Some("No uninstaller is registered for that selection".to_string());
            cx.notify();
            return;
        }
        let count = commands.len();
        let review = targets.last().cloned();
        self.notice = Some(format!("Running {count} uninstaller(s)…"));
        self.app_task = Some(cx.spawn(async move |this, cx| {
            let mut failed = 0;
            for command in commands {
                let ok = cx
                    .background_spawn(async move { dfe_vfs::run_uninstaller(&command) })
                    .await;
                if !ok {
                    failed += 1;
                }
            }
            this.update(cx, |this, cx| {
                let review_name = review.as_ref().map(|app| app.name.clone());
                this.notice = Some(if failed == 0 {
                    match &review_name {
                        Some(name) => format!(
                            "Uninstalled {count} app(s) - reviewing leftovers for {name}"
                        ),
                        None => format!("Uninstalled {count} app(s)"),
                    }
                } else {
                    format!("{failed} of {count} uninstallers did not finish cleanly - try Force remove")
                });
                this.app_task = None;
                this.refresh_apps(cx);
                if let Some(target) = review {
                    // A bootstrapper uninstaller can exit while its real window
                    // keeps running: only review leftovers once the app is gone.
                    let still_installed = if target.id.starts_with("unregistered:") {
                        target
                            .install_location
                            .as_deref()
                            .map(|location| std::path::Path::new(location).exists())
                            .unwrap_or(false)
                    } else {
                        this.apps.iter().any(|app| app.id == target.id)
                    };
                    if still_installed {
                        // Bootstrappers exit early: give the real uninstaller a
                        // few seconds, then review once the app is gone.
                        let delayed = target.clone();
                        this.notice = Some(format!(
                            "{} is still installed - waiting for the uninstaller\u{2026}",
                            target.name
                        ));
                        this.app_task = Some(cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(std::time::Duration::from_secs(4))
                                .await;
                            this.update(cx, |this, cx| {
                                this.refresh_apps(cx);
                                let still_installed = if delayed.id.starts_with("unregistered:")
                                {
                                    delayed
                                        .install_location
                                        .as_deref()
                                        .map(|location| std::path::Path::new(location).exists())
                                        .unwrap_or(false)
                                } else {
                                    this.apps.iter().any(|app| app.id == delayed.id)
                                };
                                if still_installed {
                                    this.notice = Some(format!(
                                        "{} is still installed - use Inspect to review leftovers when it is gone",
                                        delayed.name
                                    ));
                                } else {
                                    this.inspect_entry(delayed.clone(), cx);
                                    this.scan_leftovers_for(delayed, cx);
                                }
                                this.app_task = None;
                                cx.notify();
                            })
                            .ok();
                        }));
                    } else {
                        this.inspect_entry(target.clone(), cx);
                        this.scan_leftovers_for(target, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }
}

impl Render for ExplorerApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.window_width = f32::from(window.bounds().size.width);
        self.window_height = f32::from(window.bounds().size.height);
        // A notice is a toast: it fades in, holds, fades out, then clears itself.
        if self.notice.is_some() && self.notice_task.is_none() {
            let shown = self.notice.clone().unwrap_or_default();
            self.notice_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(4)).await;
                this.update(cx, |this, cx| {
                    if this.notice.as_deref() == Some(shown.as_str()) {
                        this.notice = None;
                    }
                    this.notice_task = None;
                    // Re-render: if a newer notice replaced this one, it gets its own timer.
                    cx.notify();
                })
                .ok();
            }));
        }
        if self.page == AppPage::Explorer {
            self.refresh_side_preview(cx);
            self.check_remote_question(cx);
        }
        components::media::remember_window(window);
        if let Some(path) = self.pending_media_open.take() {
            self.open_media_file(path, cx);
        }
        if self.page != AppPage::Media {
            media_engine::hide_video();
        }
        let canvas: AnyElement = match self.page {
            AppPage::Explorer => self.explorer_workspace(cx).into_any_element(),
            AppPage::DiskAnalyzer => self.disk_analyzer_view(cx).into_any_element(),
            AppPage::Media => self.media_view(window, cx),
            AppPage::Dashboard => self.dashboard_view(cx).into_any_element(),
            AppPage::Storage => self.storage_view(cx).into_any_element(),
            AppPage::JunkCleaner => self.junk_cleaner_view(cx).into_any_element(),
            AppPage::Uninstaller => self.uninstaller_view(cx).into_any_element(),
            AppPage::Settings => self.settings_view(cx).into_any_element(),
        };
        div()
            .id("root")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::bg()))
            .text_color(rgb(theme::text()))
            .text_size(px(theme::FONT_BODY))
            .font_family(theme::UI_FONT)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(self.tab_strip(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap_3()
                    .px_3()
                    .pb_3()
                    .child(self.sidebar(cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .rounded(px(theme::RADIUS_XL))
                            .border_1()
                            .border_color(rgba(theme::border_soft()))
                            .bg(rgb(theme::popover()))
                            .child(canvas),
                    ),
            )
            .when_some(self.notice.clone(), |root, notice| {
                let key = notice.bytes().fold(0u64, |acc, byte| {
                    acc.wrapping_mul(31).wrapping_add(u64::from(byte))
                });
                root.child(
                    div()
                        .absolute()
                        .left(px(0.))
                        .right(px(0.))
                        .bottom(px(74.))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .max_w(px(680.))
                                .rounded_full()
                                .border_1()
                                .border_color(rgba(theme::border()))
                                .bg(rgb(theme::popover()))
                                .shadow_lg()
                                .px_4()
                                .py_2()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_size(px(theme::FONT_META))
                                .text_color(rgb(theme::text_soft()))
                                .with_animation(
                                    ("toast", key),
                                    Animation::new(millis(4000)),
                                    |toast, delta| {
                                        let opacity = if delta < 0.06 {
                                            delta / 0.06
                                        } else if delta > 0.92 {
                                            (1. - delta) / 0.08
                                        } else {
                                            1.
                                        };
                                        toast.opacity(opacity).mt(px(10. * (1. - opacity)))
                                    },
                                )
                                .child(icons::icon(icons::INFO, 13., theme::accent()))
                                .child(div().flex_1().min_w_0().truncate().child(notice))
                                .child(
                                    div()
                                        .id("notice-close")
                                        .size(px(18.))
                                        .rounded_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|style| style.bg(rgba(theme::hover_strong())))
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.notice = None;
                                            cx.notify();
                                        }))
                                        .child(icons::icon(icons::X, 11., theme::muted())),
                                ),
                        ),
                )
            })
            .child(self.dock(cx))
            .when(self.sort_menu_open, |root| {
                root.child(deferred(self.sort_overlay(cx)))
            })
            .when(self.view_menu_open, |root| {
                root.child(deferred(self.view_overlay(cx)))
            })
            .when(self.scan_open, |root| {
                root.child(deferred(self.disk_usage_view(cx)))
            })
            .when(self.elevate_prompt, |root| {
                root.child(deferred(self.elevate_modal(cx)))
            })
            .when(self.context_menu.is_some(), |root| {
                root.child(deferred(self.context_menu_view(cx)))
            })
            .when(
                self.media
                    .as_ref()
                    .is_some_and(|media| media.track_menu.is_some()),
                |root| root.child(deferred(self.media_track_menu_view(cx))),
            )
            .when(self.quick_look.is_some(), |root| {
                root.child(deferred(self.quick_look_view(window, cx)))
            })
            .when(self.palette_open, |root| {
                root.child(deferred(self.palette(cx)))
            })
            .when(
                self.app_active.is_some() && self.page == AppPage::Uninstaller,
                |root| root.child(deferred(self.leftover_modal(cx))),
            )
            .when(
                self.wizard.is_some() && self.page == AppPage::Uninstaller,
                |root| root.child(deferred(self.uninstall_wizard_modal(cx))),
            )
            .when(self.install_monitor_open, |root| {
                root.child(deferred(self.install_monitor_modal(cx)))
            })
            .when(self.recycle_confirm.is_some(), |root| {
                root.child(deferred(self.recycle_confirm_modal(cx)))
            })
            .when(self.compare.is_some(), |root| {
                root.child(deferred(self.compare_modal(cx)))
            })
            .when(self.tab_menu.is_some(), |root| {
                root.child(deferred(self.tab_menu_view(cx)))
            })
            .when(self.sessions_open, |root| {
                root.child(deferred(self.sessions_modal(cx)))
            })
            .when(self.convert.is_some(), |root| {
                root.child(deferred(self.convert_modal(cx)))
            })
            .when(self.organizer.is_some(), |root| {
                root.child(deferred(self.organizer_modal(cx)))
            })
            .when(self.quick_search.is_some(), |root| {
                root.child(deferred(self.quick_search_panel(cx)))
            })
            .when(self.bulk_rename.is_some(), |root| {
                root.child(deferred(self.bulk_rename_modal(cx)))
            })
            .when(self.shelf_open, |root| {
                root.child(deferred(self.shelf_panel(cx)))
            })
            .when(self.remote_ask.is_some(), |root| {
                root.child(deferred(self.remote_ask_modal(cx)))
            })
            .when(self.remote_connect.is_some(), |root| {
                root.child(deferred(self.remote_connect_modal(cx)))
            })
            .when(self.nearby.has_offer(), |root| {
                root.child(deferred(self.nearby_offer_modal(cx)))
            })
            .when(self.nearby.has_pairing(), |root| {
                root.child(deferred(self.nearby_pair_modal(cx)))
            })
            .when(self.nearby.has_send_picker(), |root| {
                root.child(deferred(self.nearby_send_modal(cx)))
            })
            .when(self.update.available.is_some(), |root| {
                root.child(deferred(self.update_modal(cx)))
            })
            .when(self.properties.is_some(), |root| {
                root.child(deferred(self.properties_modal(cx)))
            })
            .when(self.conflict.is_some(), |root| {
                root.child(deferred(self.conflict_modal(cx)))
            })
            .when(self.resume_copy.is_some(), |root| {
                root.child(deferred(self.resume_copy_modal(cx)))
            })
            .when(self.language_picker.is_some(), |root| {
                root.child(deferred(self.language_picker_view(cx)))
            })
    }
}

/// Search matches words, not substrings: "note" finds NotePad, not Noteworthy.
fn app_matches(app: &InstalledApp, needle: &str) -> bool {
    text_matches(
        &format!(
            "{} {} {}",
            app.name,
            app.publisher.clone().unwrap_or_default(),
            app.version.clone().unwrap_or_default()
        ),
        needle,
    )
}

fn text_matches(text: &str, needle: &str) -> bool {
    let words = split_words(text);
    needle
        .split_whitespace()
        .all(|query| prefers_word_prefix(&words, &query.to_lowercase()))
}

/// A query token matches when it starts a word, or when it joins the camel-case
/// words it was split from (`notepad` finds `NotePad`).
fn prefers_word_prefix(words: &[String], query: &str) -> bool {
    if words.iter().any(|word| word.starts_with(query)) {
        return true;
    }
    let mut joined = String::new();
    for start in 0..words.len() {
        joined.clear();
        for word in &words[start..] {
            joined.push_str(word);
            if joined.len() >= query.len() {
                break;
            }
        }
        if joined.starts_with(query) {
            return true;
        }
    }
    false
}

/// Words split on punctuation and camel case, lowercased.
fn split_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut previous_lower = false;
    for character in text.chars() {
        if !character.is_alphanumeric() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current).to_lowercase());
            }
            previous_lower = false;
            continue;
        }
        if character.is_uppercase() && previous_lower && !current.is_empty() {
            words.push(std::mem::take(&mut current).to_lowercase());
        }
        previous_lower = character.is_lowercase() || character.is_numeric();
        current.push(character);
    }
    if !current.is_empty() {
        words.push(current.to_lowercase());
    }
    words
}

fn menu_divider() -> Div {
    div().my_1().h(px(1.)).bg(rgba(theme::border_soft()))
}

/// Send a path to the Recycle Bin; when the shell refuses (protected files,
/// no Recycle Bin on the volume, a broken shell handler), delete it for real
/// with the fast parallel remover. Returns true when it was recycled.
pub(crate) fn trash_or_delete(path: &str) -> Result<bool, String> {
    match trash::delete(path) {
        Ok(()) => Ok(true),
        Err(trash_error) => dfe_vfs::remove_path(Path::new(path))
            .map(|()| false)
            .map_err(|error| format!("{trash_error}; {error}")),
    }
}

fn group_label(label: &'static str) -> Div {
    div()
        .pt_2()
        .pb_1()
        .text_size(px(theme::FONT_TINY))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme::faint()))
        .child(label)
}

fn open_terminal_at(path: &str) {
    #[cfg(target_os = "windows")]
    {
        let mut command = std::process::Command::new("wt");
        command.arg("-d").arg(path);
        if command.spawn().is_err() {
            let _ = std::process::Command::new("powershell")
                .arg("-NoExit")
                .arg("-Command")
                .arg(format!(
                    "Set-Location -LiteralPath '{}'",
                    path.replace('\'', "''")
                ))
                .spawn();
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg("-a")
            .arg("Terminal")
            .arg(path)
            .spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("x-terminal-emulator")
            .current_dir(path)
            .spawn();
    }
}

/// A valid 16x16 white 24-bit bitmap for the "New bitmap image" action.
fn blank_bitmap() -> Vec<u8> {
    const SIDE: u32 = 16;
    let row = (SIDE * 3).div_ceil(4) * 4;
    let pixels = row * SIDE;
    let mut data = Vec::with_capacity((54 + pixels) as usize);
    data.extend_from_slice(b"BM");
    data.extend_from_slice(&(54 + pixels).to_le_bytes());
    data.extend_from_slice(&0u16.to_le_bytes());
    data.extend_from_slice(&0u16.to_le_bytes());
    data.extend_from_slice(&54u32.to_le_bytes());
    data.extend_from_slice(&40u32.to_le_bytes());
    data.extend_from_slice(&(SIDE as i32).to_le_bytes());
    data.extend_from_slice(&(SIDE as i32).to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&24u16.to_le_bytes());
    data.extend_from_slice(&0u32.to_le_bytes());
    data.extend_from_slice(&pixels.to_le_bytes());
    data.extend_from_slice(&2835i32.to_le_bytes());
    data.extend_from_slice(&2835i32.to_le_bytes());
    data.extend_from_slice(&0u32.to_le_bytes());
    data.extend_from_slice(&0u32.to_le_bytes());
    data.resize((54 + pixels) as usize, 0xff);
    data
}

fn unique_target(dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let path = Path::new(name);
    let (stem, ext) = if is_dir {
        (name.to_string(), None)
    } else {
        (
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(name)
                .to_string(),
            path.extension().and_then(|ext| ext.to_str()),
        )
    };
    for index in 2.. {
        let candidate = match ext {
            Some(ext) => format!("{stem} ({index}).{ext}"),
            None => format!("{stem} ({index})"),
        };
        let target = dir.join(candidate);
        if !target.exists() {
            return target;
        }
    }
    unreachable!()
}

fn same_path(a: &str, b: &str) -> bool {
    a.trim_end_matches(['\\', '/'])
        .eq_ignore_ascii_case(b.trim_end_matches(['\\', '/']))
}

/// Paths the explorer reads itself, in batches. Archives, remote servers and
/// the Recycle Bin go through their own providers.
fn is_streamable_path(path: &str) -> bool {
    !dfe_vfs::is_remote_path(path)
        && !dfe_vfs::is_archive_path(path)
        && !dfe_vfs::is_recycle_path(path)
        && !dfe_vfs::is_network_path(path)
}

/// "C:\" for any path on that volume, so per-drive state has one key.
fn volume_root(path: &str) -> Option<String> {
    match std::path::Path::new(path).components().next()? {
        std::path::Component::Prefix(prefix) => {
            Some(format!("{}\\", prefix.as_os_str().to_string_lossy()))
        }
        _ => None,
    }
}

/// A launch target arrives as `C:`, `C:\` or `C:\"` depending on the shell
/// that started us. A drive root must keep its slash, because `C:` alone means
/// "wherever C: was last" rather than the root of the drive.
fn launch_target(target: &str) -> String {
    let cleaned = target
        .trim()
        .trim_matches('"')
        .trim_end_matches(['\\', '/']);
    if cleaned.len() == 2 && cleaned.ends_with(':') {
        format!("{cleaned}\\")
    } else {
        cleaned.to_string()
    }
}

fn open_path(path: &str) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer").arg(path).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(path).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_targets_keep_a_drive_root_absolute() {
        assert_eq!(launch_target("C:"), "C:\\");
        assert_eq!(launch_target("C:\\"), "C:\\");
        assert_eq!(launch_target("C:\\\""), "C:\\");
        assert_eq!(launch_target("\"C:\\\""), "C:\\");
        assert_eq!(launch_target("E:\\Work"), "E:\\Work");
        assert_eq!(launch_target("E:\\Work\\"), "E:\\Work");
    }

    #[test]
    fn duplicate_names_get_a_counter() {
        let dir = std::env::temp_dir().join(format!("dfe-unique-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("report.pdf"), b"x").unwrap();
        assert_eq!(
            unique_target(&dir, "report.pdf", false),
            dir.join("report (2).pdf")
        );
        std::fs::write(dir.join("report (2).pdf"), b"x").unwrap();
        assert_eq!(
            unique_target(&dir, "report.pdf", false),
            dir.join("report (3).pdf")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn search_matches_words_not_substrings() {
        assert!(super::text_matches("NotePad 3.3.0", "note"));
        assert!(!super::text_matches("WinAppRuntime.Main.1.8", "note"));
        assert!(super::text_matches("WinAppRuntime", "runtime"));
        assert!(super::text_matches("NotePad 3.3.0", "notepad 3"));
    }
}
