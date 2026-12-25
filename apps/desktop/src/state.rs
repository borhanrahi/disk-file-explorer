use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use dfe_core::{DirListing, DriveInfo, EntryInfo, EntryKind, Location};
use dfe_vfs::{
    ArchiveVfs, LocalVfs, NetworkVfs, RecycleVfs, VfsProvider, home_path, is_archive_path,
    is_network_path, is_recycle_path, known_locations, list_drives,
};
use gpui::UniformListScrollHandle;

use crate::app::AppPage;

/// 0 = 1024-based KB/MB/GB, 1 = IEC KiB/MiB/GiB, 2 = 1000-based kB/MB/GB.
static SIZE_UNITS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Modified,
    Type,
    Size,
    Created,
    Accessed,
    Extension,
    Path,
}

impl SortKey {
    pub fn key(self) -> &'static str {
        match self {
            SortKey::Name => "name",
            SortKey::Modified => "modified",
            SortKey::Type => "type",
            SortKey::Size => "size",
            SortKey::Created => "created",
            SortKey::Accessed => "accessed",
            SortKey::Extension => "extension",
            SortKey::Path => "path",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "name" => SortKey::Name,
            "modified" => SortKey::Modified,
            "type" => SortKey::Type,
            "size" => SortKey::Size,
            "created" => SortKey::Created,
            "accessed" => SortKey::Accessed,
            "extension" => SortKey::Extension,
            "path" => SortKey::Path,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            SortKey::Name => "Name",
            SortKey::Modified => "Date modified",
            SortKey::Type => "Type",
            SortKey::Size => "Size",
            SortKey::Created => "Date created",
            SortKey::Accessed => "Date accessed",
            SortKey::Extension => "Extension",
            SortKey::Path => "Path",
        }
    }
}

/// One metadata column of the Details view. Name is always shown first, so it
/// is not part of this set; every column doubles as a sort key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Modified,
    Type,
    Size,
    Created,
    Accessed,
    Extension,
    Path,
}

impl Column {
    pub const ALL: [Column; 7] = [
        Column::Modified,
        Column::Type,
        Column::Size,
        Column::Created,
        Column::Accessed,
        Column::Extension,
        Column::Path,
    ];

    pub fn key(self) -> &'static str {
        self.sort_key().key()
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|column| column.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            Column::Modified => "MODIFIED",
            Column::Type => "TYPE",
            Column::Size => "SIZE",
            Column::Created => "CREATED",
            Column::Accessed => "ACCESSED",
            Column::Extension => "EXT",
            Column::Path => "PATH",
        }
    }

    /// Menu-style name, unlike the upper-case table header.
    pub fn title(self) -> &'static str {
        match self {
            Column::Modified => "Date modified",
            Column::Type => "Type",
            Column::Size => "Size",
            Column::Created => "Date created",
            Column::Accessed => "Date accessed",
            Column::Extension => "Extension",
            Column::Path => "Full path",
        }
    }

    pub fn sort_key(self) -> SortKey {
        match self {
            Column::Modified => SortKey::Modified,
            Column::Type => SortKey::Type,
            Column::Size => SortKey::Size,
            Column::Created => SortKey::Created,
            Column::Accessed => SortKey::Accessed,
            Column::Extension => SortKey::Extension,
            Column::Path => SortKey::Path,
        }
    }

    /// Fixed width in logical pixels, shared by the header and every row.
    pub fn width(self) -> f32 {
        match self {
            Column::Modified | Column::Created | Column::Accessed => 132.,
            Column::Type => 118.,
            Column::Size => 90.,
            Column::Extension => 74.,
            Column::Path => 210.,
        }
    }
}

/// The five ways a folder can be laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    /// The classic table: name, modified, type, size.
    Details,
    /// Compact rows without the metadata columns.
    List,
    /// Cards with thumbnails.
    Grid,
    /// Finder-style columns, one per path segment.
    Columns,
    /// Large thumbnail wall.
    Photos,
}

impl ViewMode {
    pub fn key(self) -> &'static str {
        match self {
            ViewMode::Details => "details",
            ViewMode::List => "list",
            ViewMode::Grid => "grid",
            ViewMode::Columns => "columns",
            ViewMode::Photos => "photos",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "details" => ViewMode::Details,
            "list" => ViewMode::List,
            "grid" => ViewMode::Grid,
            "columns" => ViewMode::Columns,
            "photos" => ViewMode::Photos,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            ViewMode::Details => "Details",
            ViewMode::List => "List",
            ViewMode::Grid => "Grid",
            ViewMode::Columns => "Columns",
            ViewMode::Photos => "Photos",
        }
    }

    pub const ALL: [ViewMode; 5] = [
        ViewMode::Details,
        ViewMode::List,
        ViewMode::Grid,
        ViewMode::Columns,
        ViewMode::Photos,
    ];
}

/// How the current listing is split into headed groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupBy {
    None,
    Name,
    Type,
    Modified,
    Created,
    Accessed,
    Size,
    Extension,
}

impl GroupBy {
    pub fn key(self) -> &'static str {
        match self {
            GroupBy::None => "none",
            GroupBy::Name => "name",
            GroupBy::Type => "type",
            GroupBy::Modified => "modified",
            GroupBy::Created => "created",
            GroupBy::Accessed => "accessed",
            GroupBy::Size => "size",
            GroupBy::Extension => "extension",
        }
    }

    pub fn from_key(key: &str) -> Self {
        match key {
            "name" => GroupBy::Name,
            "type" => GroupBy::Type,
            "modified" => GroupBy::Modified,
            "created" => GroupBy::Created,
            "accessed" => GroupBy::Accessed,
            "size" => GroupBy::Size,
            "extension" => GroupBy::Extension,
            _ => GroupBy::None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            GroupBy::None => "None",
            GroupBy::Name => "Name",
            GroupBy::Type => "Type",
            GroupBy::Modified => "Date modified",
            GroupBy::Created => "Date created",
            GroupBy::Accessed => "Date accessed",
            GroupBy::Size => "Size",
            GroupBy::Extension => "Extension",
        }
    }

    pub const ALL: [GroupBy; 8] = [
        GroupBy::None,
        GroupBy::Name,
        GroupBy::Type,
        GroupBy::Modified,
        GroupBy::Created,
        GroupBy::Accessed,
        GroupBy::Size,
        GroupBy::Extension,
    ];
}

/// One display line of the file list: a group heading or an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Group { label: String, count: usize },
    Entry { index: usize },
}

/// A Miller-column track: one folder's listing beside its siblings.
#[derive(Debug, Clone)]
pub struct ColumnView {
    pub path: String,
    pub entries: Vec<EntryInfo>,
    /// Path of the entry selected in this column (the child column's folder).
    pub selected: Option<String>,
}

/// How one name differs between two compared folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompareKind {
    LeftOnly,
    RightOnly,
    /// Present on both sides, with the fields that differ.
    Different(String),
    Same,
}

#[derive(Debug, Clone)]
pub struct CompareRow {
    pub name: String,
    pub kind: CompareKind,
    pub left: Option<EntryInfo>,
    pub right: Option<EntryInfo>,
}

/// Match two folder listings by name and report what differs.
pub fn compare_listings(left: &[EntryInfo], right: &[EntryInfo]) -> Vec<CompareRow> {
    let mut rows = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for left_entry in left {
        let key = left_entry.name.to_lowercase();
        seen.insert(key.clone());
        match right.iter().find(|entry| entry.name.to_lowercase() == key) {
            None => rows.push(CompareRow {
                name: left_entry.name.clone(),
                kind: CompareKind::LeftOnly,
                left: Some(left_entry.clone()),
                right: None,
            }),
            Some(right_entry) => {
                let mut reasons = Vec::new();
                if left_entry.kind != right_entry.kind {
                    reasons.push("kind");
                } else if left_entry.size != right_entry.size {
                    reasons.push("size");
                }
                if left_entry.modified_ms != right_entry.modified_ms {
                    reasons.push("date");
                }
                rows.push(CompareRow {
                    name: left_entry.name.clone(),
                    kind: if reasons.is_empty() {
                        CompareKind::Same
                    } else {
                        CompareKind::Different(reasons.join(", "))
                    },
                    left: Some(left_entry.clone()),
                    right: Some(right_entry.clone()),
                });
            }
        }
    }
    for right_entry in right {
        let key = right_entry.name.to_lowercase();
        if seen.contains(&key) {
            continue;
        }
        rows.push(CompareRow {
            name: right_entry.name.clone(),
            kind: CompareKind::RightOnly,
            left: None,
            right: Some(right_entry.clone()),
        });
    }
    rows.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    rows
}

/// A tab: one folder history and its listing.
#[derive(Debug, Clone)]
pub struct Tab {
    pub title: String,
    pub history: Vec<String>,
    pub index: usize,
    pub listing: Option<DirListing>,
    pub error: Option<String>,
    /// Pinned tabs stay first and need a deliberate click to close.
    pub pinned: bool,
    /// A name the user gave the tab instead of the folder's.
    pub name: Option<String>,
    /// The page this tab shows (Explorer, Uninstaller, Disk Analyzer, ...).
    pub page: AppPage,
}

impl Tab {
    pub fn new(path: String) -> Self {
        let title = title_for(&path);
        Self {
            title,
            history: vec![path],
            index: 0,
            listing: None,
            error: None,
            pinned: false,
            name: None,
            page: AppPage::Explorer,
        }
    }

    pub fn current_path(&self) -> &str {
        self.history
            .get(self.index)
            .map(String::as_str)
            .unwrap_or("C:\\")
    }

    /// What the tab strip shows: the user's name, else the folder's.
    pub fn display_title(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.title.clone())
    }

    /// Keep the label in step with what this tab shows: the folder's name on
    /// the Explorer page, the sidebar item's name on every other page.
    pub fn refresh_title(&mut self) {
        self.title = if self.page == AppPage::Explorer {
            title_for(self.current_path())
        } else {
            self.page.title().to_string()
        };
    }

    pub fn load(&mut self) -> Result<(), String> {
        let path = self.current_path().to_string();
        match load_listing(&path) {
            Ok(listing) => {
                self.title = if self.page == AppPage::Explorer {
                    title_for(&listing.path)
                } else {
                    self.page.title().to_string()
                };
                self.listing = Some(listing);
                self.error = None;
                Ok(())
            }
            Err(error) => {
                self.error = Some(error.clone());
                Err(error)
            }
        }
    }

    /// Rebuild a tab from a saved session entry, listing loaded later.
    pub fn from_saved(saved: &dfe_vfs::settings::SavedTab) -> Self {
        let history = if saved.history.is_empty() {
            vec!["C:\\".to_string()]
        } else {
            saved.history.clone()
        };
        let index = saved.index.min(history.len().saturating_sub(1));
        let page = saved
            .page
            .as_deref()
            .and_then(AppPage::from_key)
            .unwrap_or(AppPage::Explorer);
        let title = if page == AppPage::Explorer {
            title_for(&history[index])
        } else {
            page.title().to_string()
        };
        Self {
            title,
            history,
            index,
            listing: None,
            error: None,
            pinned: saved.pinned,
            name: saved.name.clone(),
            page,
        }
    }

    pub fn to_saved(&self) -> dfe_vfs::settings::SavedTab {
        dfe_vfs::settings::SavedTab {
            history: self.history.clone(),
            index: self.index,
            name: self.name.clone(),
            pinned: self.pinned,
            page: Some(self.page.key().to_string()),
        }
    }

    pub fn navigate(&mut self, path: String) {
        self.history.truncate(self.index + 1);
        if self.history.last().map(String::as_str) != Some(path.as_str()) {
            self.history.push(path);
        }
        self.index = self.history.len() - 1;
        let _ = self.load();
    }

    /// Change the folder shown without reading it: the explorer streams the
    /// listing in from a worker thread and fills it as batches arrive.
    pub fn navigate_lazy(&mut self, path: String) {
        self.history.truncate(self.index + 1);
        if self.history.last().map(String::as_str) != Some(path.as_str()) {
            self.history.push(path);
        }
        self.index = self.history.len() - 1;
        let current = self.current_path().to_string();
        self.error = None;
        self.listing = Some(DirListing {
            parent: std::path::Path::new(&current)
                .parent()
                .map(|parent| parent.to_string_lossy().to_string()),
            path: current,
            entries: Vec::new(),
            read_errors: 0,
        });
        self.refresh_title();
    }

    pub fn back(&mut self) {
        if self.index > 0 {
            self.index -= 1;
            let _ = self.load();
        }
    }

    pub fn forward(&mut self) {
        if self.index + 1 < self.history.len() {
            self.index += 1;
            let _ = self.load();
        }
    }

    pub fn up(&mut self) {
        if let Some(parent) = self
            .listing
            .as_ref()
            .and_then(|listing| listing.parent.clone())
        {
            self.navigate(parent);
        }
    }
}

/// Read any supported location: the disk, the Recycle Bin or an archive.
pub fn load_listing(path: &str) -> Result<DirListing, String> {
    let result = if is_recycle_path(path) {
        RecycleVfs.list(path)
    } else if is_archive_path(path) {
        ArchiveVfs.list(path)
    } else if is_network_path(path) {
        NetworkVfs.list(path)
    } else if dfe_vfs::ftp::is_ftp_path(path) {
        dfe_vfs::FtpVfs.list(path)
    } else if dfe_vfs::sftp::is_sftp_path(path) {
        dfe_vfs::SftpVfs.list(path)
    } else {
        LocalVfs.list(path)
    };
    result.map_err(|error| error.to_string())
}

/// Quick filter chips above the listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickFilter {
    All,
    Folders,
    Files,
    Archives,
    Media,
}

impl QuickFilter {
    pub fn label(self) -> &'static str {
        match self {
            QuickFilter::All => "All",
            QuickFilter::Folders => "Folders",
            QuickFilter::Files => "Files",
            QuickFilter::Archives => "Archives",
            QuickFilter::Media => "Media",
        }
    }

    pub fn matches(self, entry: &EntryInfo) -> bool {
        const ARCHIVES: [&str; 8] = ["zip", "rar", "7z", "tar", "gz", "xz", "zst", "iso"];
        const MEDIA: [&str; 23] = [
            "png", "jpg", "jpeg", "gif", "webp", "avif", "svg", "bmp", "ico", "mp4", "mkv", "mov",
            "webm", "avi", "wmv", "mp3", "flac", "wav", "ogg", "opus", "m4a", "aac", "webp",
        ];
        match self {
            QuickFilter::All => true,
            QuickFilter::Folders => entry.kind == EntryKind::Directory,
            QuickFilter::Files => entry.kind == EntryKind::File,
            QuickFilter::Archives => entry
                .extension
                .as_deref()
                .map(|extension| ARCHIVES.contains(&extension))
                .unwrap_or(false),
            QuickFilter::Media => entry
                .extension
                .as_deref()
                .map(|extension| MEDIA.contains(&extension))
                .unwrap_or(false),
        }
    }
}

/// Everything one explorer pane owns. The window keeps two of these when it
/// is split, and every control works on whichever pane has focus.
pub struct Pane {
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub sort_key: SortKey,
    pub sort_dir: i8,
    pub view: ViewMode,
    pub group_by: GroupBy,
    /// Metadata columns shown in the Details view, left to right.
    pub detail_columns: Vec<Column>,
    pub show_hidden: bool,
    pub filter: String,
    pub filter_editing: bool,
    pub quick_filter: QuickFilter,
    pub selection: Vec<String>,
    pub anchor: Option<usize>,
    pub path_editing: bool,
    /// True while the whole path draft is selected (after opening the field).
    pub path_selected: bool,
    pub path_draft: String,
    pub visible: Arc<Vec<EntryInfo>>,
    /// Display rows: entries plus group headings when grouping is on.
    pub rows: Arc<Vec<Row>>,
    /// Miller columns for the Columns view, rebuilt on every refresh.
    pub columns: Vec<ColumnView>,
    pub scroll: UniformListScrollHandle,
}

impl Pane {
    pub fn new(tab: Tab) -> Self {
        Self::from_tabs(vec![tab], 0)
    }

    pub fn from_tabs(tabs: Vec<Tab>, active: usize) -> Self {
        let active = active.min(tabs.len().saturating_sub(1));
        let mut pane = Self {
            tabs,
            active,
            sort_key: SortKey::Name,
            sort_dir: 1,
            view: ViewMode::Grid,
            group_by: GroupBy::None,
            detail_columns: vec![Column::Modified, Column::Type, Column::Size],
            show_hidden: false,
            filter: String::new(),
            filter_editing: false,
            quick_filter: QuickFilter::All,
            selection: Vec::new(),
            anchor: None,
            path_editing: false,
            path_selected: false,
            path_draft: String::new(),
            visible: Arc::new(Vec::new()),
            rows: Arc::new(Vec::new()),
            columns: Vec::new(),
            scroll: UniformListScrollHandle::new(),
        };
        pane.active = active;
        pane.rebuild();
        pane
    }

    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active.min(self.tabs.len().saturating_sub(1))]
    }

    pub fn tab_mut(&mut self) -> &mut Tab {
        let index = self.active.min(self.tabs.len().saturating_sub(1));
        &mut self.tabs[index]
    }

    pub fn current_path(&self) -> String {
        self.tab().current_path().to_string()
    }

    /// Apply the pane's filters, sort, grouping and columns to the listing.
    pub fn rebuild(&mut self) {
        let mut entries = visible_entries(
            self.tab().listing.as_ref(),
            self.show_hidden,
            &self.filter,
            self.sort_key,
            self.sort_dir,
        );
        entries.retain(|entry| self.quick_filter.matches(entry));
        if !self.selection.is_empty()
            && !self
                .selection
                .iter()
                .any(|path| entries.iter().any(|entry| &entry.path == path))
        {
            self.selection.clear();
            self.anchor = None;
        }
        self.rows = Arc::new(grouped_rows(&entries, self.group_by));
        self.visible = Arc::new(entries);
        self.columns = if self.view == ViewMode::Columns {
            build_columns(
                &self.current_path(),
                self.show_hidden,
                self.selection.last().cloned(),
            )
        } else {
            Vec::new()
        };
    }

    /// Index of the selected entry inside the visible list.
    pub fn selected_index(&self) -> Option<usize> {
        let selected = self.selection.last()?;
        self.visible
            .iter()
            .position(|entry| &entry.path == selected)
    }

    pub fn selected_entry(&self) -> Option<&EntryInfo> {
        let selected = self.selection.last()?;
        self.visible.iter().find(|entry| &entry.path == selected)
    }
}

/// Miller columns: every ancestor's listing from the drive root down to the
/// current folder, each marking the child folder it leads into.
pub fn build_columns(
    current_path: &str,
    show_hidden: bool,
    selected: Option<String>,
) -> Vec<ColumnView> {
    let mut chain: Vec<String> = split_path(current_path)
        .into_iter()
        .map(|(_, full)| full)
        .collect();
    if chain.is_empty() {
        return Vec::new();
    }
    // Eight columns is plenty to see where a file sits without loading a whole
    // deep tree.
    if chain.len() > 8 {
        chain.drain(..chain.len() - 8);
    }
    let mut columns = Vec::with_capacity(chain.len());
    for (index, path) in chain.iter().enumerate() {
        let Ok(listing) = load_listing(path) else {
            break;
        };
        let next = chain.get(index + 1).cloned();
        let entries: Vec<EntryInfo> = listing
            .entries
            .into_iter()
            .filter(|entry| show_hidden || !entry.hidden)
            .collect();
        let selected = if next.is_some() {
            next
        } else {
            selected.clone()
        };
        columns.push(ColumnView {
            path: path.clone(),
            entries,
            selected,
        });
    }
    columns
}

pub fn title_for(path: &str) -> String {
    if let Some(rest) = path.split_once("://").map(|(_, rest)| rest) {
        let authority = rest.split('/').next().unwrap_or(rest);
        let tail = rest.trim_end_matches('/').rsplit('/').next().unwrap_or("");
        if tail.is_empty() || tail == authority {
            return authority.to_string();
        }
        return format!("{tail} · {authority}");
    }
    let clean = path.trim_end_matches(['\\', '/']);
    if clean.len() == 2 && clean.ends_with(':') {
        return clean.to_uppercase();
    }
    clean
        .rsplit(['\\', '/'])
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(path)
        .to_string()
}

pub fn initial_state() -> (Vec<DriveInfo>, Vec<Location>, String, Tab) {
    let drives = list_drives();
    let locations = known_locations();
    let start = home_path()
        .or_else(|| drives.first().map(|drive| drive.mount_point.clone()))
        .unwrap_or_else(|| "C:\\".to_string());
    let mut tab = Tab::new(start);
    let _ = tab.load();
    (drives, locations, tab.current_path().to_string(), tab)
}

pub fn visible_entries(
    listing: Option<&DirListing>,
    show_hidden: bool,
    filter: &str,
    sort_key: SortKey,
    sort_dir: i8,
) -> Vec<EntryInfo> {
    let Some(listing) = listing else {
        return Vec::new();
    };
    let needle = filter.trim().to_lowercase();
    // One lowercase key per entry, not two allocations per comparison: a
    // 20k-entry folder sorts dozens of times while it streams in.
    let mut entries: Vec<(EntryInfo, String)> = listing
        .entries
        .iter()
        .filter(|entry| show_hidden || !entry.hidden)
        .filter(|entry| needle.is_empty() || entry.name.to_lowercase().contains(&needle))
        .map(|entry| (entry.clone(), entry.name.to_lowercase()))
        .collect();

    entries.sort_by(|a, b| {
        let rank = dir_rank(&a.0).cmp(&dir_rank(&b.0));
        if rank != Ordering::Equal {
            return rank;
        }
        let order = match sort_key {
            SortKey::Name => a.1.cmp(&b.1),
            SortKey::Modified => {
                a.0.modified_ms
                    .unwrap_or(0)
                    .cmp(&b.0.modified_ms.unwrap_or(0))
            }
            SortKey::Type => {
                a.0.extension
                    .cmp(&b.0.extension)
                    .then_with(|| a.1.cmp(&b.1))
            }
            SortKey::Size => a.0.size.cmp(&b.0.size),
            SortKey::Created => {
                a.0.created_ms
                    .unwrap_or(0)
                    .cmp(&b.0.created_ms.unwrap_or(0))
            }
            SortKey::Accessed => {
                a.0.accessed_ms
                    .unwrap_or(0)
                    .cmp(&b.0.accessed_ms.unwrap_or(0))
            }
            SortKey::Extension => {
                a.0.extension
                    .cmp(&b.0.extension)
                    .then_with(|| a.1.cmp(&b.1))
            }
            SortKey::Path => a.0.path.to_lowercase().cmp(&b.0.path.to_lowercase()),
        };
        if sort_dir >= 0 {
            order
        } else {
            order.reverse()
        }
    });
    entries.into_iter().map(|(entry, _)| entry).collect()
}

fn dir_rank(entry: &EntryInfo) -> u8 {
    if entry.kind == EntryKind::Directory {
        0
    } else {
        1
    }
}

/// Display row index of an entry inside the grouped row list.
pub fn row_of_entry(rows: &[Row], entry_index: usize) -> Option<usize> {
    rows.iter()
        .position(|row| matches!(row, Row::Entry { index } if *index == entry_index))
}

/// Turn a sorted entry list into display rows, inserting a heading before
/// every group. The entry indices stay in the same order as the sorted list.
pub fn grouped_rows(entries: &[EntryInfo], group_by: GroupBy) -> Vec<Row> {
    if group_by == GroupBy::None || entries.is_empty() {
        return (0..entries.len())
            .map(|index| Row::Entry { index })
            .collect();
    }
    let now = now_ms();
    let mut buckets: BTreeMap<(i32, String), Vec<usize>> = BTreeMap::new();
    for (index, entry) in entries.iter().enumerate() {
        let (rank, label) = group_bucket(entry, group_by, now);
        buckets.entry((rank, label)).or_default().push(index);
    }
    let mut rows = Vec::with_capacity(entries.len() + buckets.len());
    for ((_, label), indices) in buckets {
        rows.push(Row::Group {
            label,
            count: indices.len(),
        });
        for index in indices {
            rows.push(Row::Entry { index });
        }
    }
    rows
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn group_bucket(entry: &EntryInfo, group_by: GroupBy, now: u64) -> (i32, String) {
    match group_by {
        GroupBy::None => (0, String::new()),
        GroupBy::Name => {
            let first = entry
                .name
                .chars()
                .next()
                .map(|c| c.to_uppercase().next().unwrap_or(c))
                .unwrap_or('#');
            if first.is_alphabetic() {
                (first as i32, first.to_string())
            } else {
                (0, "#".to_string())
            }
        }
        GroupBy::Type => {
            if entry.kind == EntryKind::Directory {
                (0, "Folders".to_string())
            } else {
                match &entry.extension {
                    Some(extension) => (1, format!("{} files", extension.to_uppercase())),
                    None => (2, "Files without extension".to_string()),
                }
            }
        }
        GroupBy::Modified => {
            let Some(modified) = entry.modified_ms else {
                return (9, "Unknown date".to_string());
            };
            let age_days = now.saturating_sub(modified) / 86_400_000;
            match age_days {
                0 => (0, "Today".to_string()),
                1 => (1, "Yesterday".to_string()),
                2..=7 => (2, "Earlier this week".to_string()),
                8..=30 => (3, "Earlier this month".to_string()),
                31..=365 => (4, "Earlier this year".to_string()),
                _ => (5, "Older".to_string()),
            }
        }
        GroupBy::Created => {
            let Some(created) = entry.created_ms else {
                return (9, "Unknown date".to_string());
            };
            let age_days = now.saturating_sub(created) / 86_400_000;
            match age_days {
                0 => (0, "Today".to_string()),
                1 => (1, "Yesterday".to_string()),
                2..=7 => (2, "Earlier this week".to_string()),
                8..=30 => (3, "Earlier this month".to_string()),
                31..=365 => (4, "Earlier this year".to_string()),
                _ => (5, "Older".to_string()),
            }
        }
        GroupBy::Accessed => {
            let Some(accessed) = entry.accessed_ms else {
                return (9, "Unknown date".to_string());
            };
            let age_days = now.saturating_sub(accessed) / 86_400_000;
            match age_days {
                0 => (0, "Today".to_string()),
                1 => (1, "Yesterday".to_string()),
                2..=7 => (2, "Earlier this week".to_string()),
                8..=30 => (3, "Earlier this month".to_string()),
                31..=365 => (4, "Earlier this year".to_string()),
                _ => (5, "Older".to_string()),
            }
        }
        GroupBy::Extension => match &entry.extension {
            Some(extension) => (1, format!("{} files", extension.to_uppercase())),
            None => (
                if entry.kind == EntryKind::Directory {
                    0
                } else {
                    2
                },
                if entry.kind == EntryKind::Directory {
                    "Folders".to_string()
                } else {
                    "No extension".to_string()
                },
            ),
        },
        GroupBy::Size => {
            if entry.kind == EntryKind::Directory {
                return (0, "Folders".to_string());
            }
            let size = entry.size;
            if size == 0 {
                (1, "Empty".to_string())
            } else if size < 1024 * 1024 {
                (2, "Small (under 1 MB)".to_string())
            } else if size < 16 * 1024 * 1024 {
                (3, "Medium (1-16 MB)".to_string())
            } else if size < 256 * 1024 * 1024 {
                (4, "Large (16-256 MB)".to_string())
            } else {
                (5, "Huge (over 256 MB)".to_string())
            }
        }
    }
}

pub fn format_bytes(bytes: u64) -> String {
    format_bytes_in(bytes, SIZE_UNITS.load(std::sync::atomic::Ordering::Relaxed))
}

/// The formatter itself, with the unit mode passed in so it can be tested.
fn format_bytes_in(bytes: u64, mode: u8) -> String {
    let (base, units): (f64, [&str; 6]) = match mode {
        1 => (1024.0, ["B", "KiB", "MiB", "GiB", "TiB", "PiB"]),
        2 => (1000.0, ["B", "kB", "MB", "GB", "TB", "PB"]),
        _ => (1024.0, ["B", "KB", "MB", "GB", "TB", "PB"]),
    };
    if bytes == 0 {
        return format!("0 {}", units[0]);
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= base && unit + 1 < units.len() {
        value /= base;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value >= 100.0 {
        format!("{value:.0} {}", units[unit])
    } else {
        format!("{value:.1} {}", units[unit])
    }
}

/// Switch the size format: "binary" (default), "iec" or "decimal".
pub fn set_size_units(name: &str) {
    let mode = match name.to_ascii_lowercase().as_str() {
        "iec" => 1,
        "decimal" | "si" => 2,
        _ => 0,
    };
    SIZE_UNITS.store(mode, std::sync::atomic::Ordering::Relaxed);
}

pub fn format_date(ms: Option<u64>) -> String {
    let Some(ms) = ms else {
        return "—".to_string();
    };
    let secs = (ms / 1000) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year}-{month:02}-{day:02} {:02}:{:02}",
        rem / 3600,
        (rem % 3600) / 60
    )
}

/// Howard Hinnant's days-to-civil algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

pub fn split_path(path: &str) -> Vec<(String, String)> {
    if let Some((scheme, rest)) = path.split_once("://") {
        // Remote paths keep their scheme and slash separators.
        let mut segments = vec![(format!("{scheme}://"), format!("{scheme}://"))];
        let trimmed = rest.trim_end_matches('/');
        let mut acc = format!("{scheme}://");
        for part in trimmed.split('/') {
            if part.is_empty() {
                continue;
            }
            acc.push_str(part);
            acc.push('/');
            let full = acc.trim_end_matches('/').to_string();
            segments.push((part.to_string(), full));
        }
        return segments;
    }
    let mut segments = Vec::new();
    let normalized = path.replace('/', "\\");
    if normalized.starts_with(r"\\") {
        // A UNC path `\\server\share` starts at the server.
        let trimmed = normalized.trim_end_matches('\\');
        let mut parts = trimmed.trim_start_matches('\\').split('\\');
        if let Some(server) = parts.next() {
            segments.push((format!("\\\\{server}"), format!("\\\\{server}")));
            let mut acc = format!("\\\\{server}");
            for part in parts {
                acc.push('\\');
                acc.push_str(part);
                segments.push((part.to_string(), acc.clone()));
            }
        }
        return segments;
    }
    let trimmed = normalized.trim_end_matches('\\');
    let mut acc = String::new();
    for part in trimmed.split('\\') {
        if part.is_empty() {
            continue;
        }
        if acc.is_empty() {
            acc.push_str(part);
            if part.ends_with(':') {
                acc.push('\\');
            }
        } else {
            if !acc.ends_with('\\') {
                acc.push('\\');
            }
            acc.push_str(part);
        }
        segments.push((part.to_string(), acc.clone()));
    }
    segments
}

#[cfg(test)]
mod tests {
    use super::*;
    use dfe_core::{DirListing, EntryInfo, EntryKind};

    fn entry(name: &str, kind: EntryKind, size: u64) -> EntryInfo {
        EntryInfo {
            name: name.to_string(),
            path: format!("C:\\test\\{name}"),
            kind,
            size,
            modified_ms: Some(0),
            created_ms: None,
            accessed_ms: None,
            extension: name.rsplit_once('.').map(|(_, ext)| ext.to_lowercase()),
            hidden: false,
            readonly: false,
            symlink: false,
        }
    }

    #[test]
    fn bytes_use_binary_units() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1024), "1.0 KB");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(1024 * 1024), "1.0 MB");
    }

    #[test]
    fn size_units_switch() {
        assert_eq!(format_bytes_in(1536, 1), "1.5 KiB");
        assert_eq!(format_bytes_in(1500, 2), "1.5 kB");
        assert_eq!(format_bytes_in(1536, 0), "1.5 KB");
        assert_eq!(format_bytes_in(1024 * 1024, 2), "1.0 MB");
    }

    #[test]
    fn path_segments_rebuild_the_full_path() {
        let segments = split_path("C:\\Users\\Triangle\\Documents");
        assert_eq!(
            segments,
            vec![
                ("C:".to_string(), "C:\\".to_string()),
                ("Users".to_string(), "C:\\Users".to_string()),
                ("Triangle".to_string(), "C:\\Users\\Triangle".to_string()),
                (
                    "Documents".to_string(),
                    "C:\\Users\\Triangle\\Documents".to_string()
                ),
            ]
        );
    }

    #[test]
    fn unc_and_remote_paths_split_from_their_root() {
        assert_eq!(
            split_path("\\\\server\\share\\docs"),
            vec![
                ("\\\\server".to_string(), "\\\\server".to_string()),
                ("share".to_string(), "\\\\server\\share".to_string()),
                ("docs".to_string(), "\\\\server\\share\\docs".to_string()),
            ]
        );
        assert_eq!(
            split_path("sftp://me@host/home/me"),
            vec![
                ("sftp://".to_string(), "sftp://".to_string()),
                ("me@host".to_string(), "sftp://me@host".to_string()),
                ("home".to_string(), "sftp://me@host/home".to_string()),
                ("me".to_string(), "sftp://me@host/home/me".to_string()),
            ]
        );
    }

    #[test]
    fn titles_come_from_the_last_segment() {
        assert_eq!(title_for("C:\\Users\\Triangle"), "Triangle");
        assert_eq!(title_for("C:\\"), "C:");
        assert_eq!(title_for("D:"), "D:");
        assert_eq!(title_for("ftp://me@host/pub"), "pub · me@host");
        assert_eq!(title_for("sftp://host"), "host");
    }

    #[test]
    fn page_tabs_are_named_after_the_sidebar_item() {
        let mut tab = Tab::new("C:\\Users\\Triangle".to_string());
        assert_eq!(tab.display_title(), "Triangle");
        tab.page = AppPage::DiskAnalyzer;
        tab.refresh_title();
        assert_eq!(tab.display_title(), "Disk Analyzer");
        tab.page = AppPage::Explorer;
        tab.refresh_title();
        assert_eq!(tab.display_title(), "Triangle");
        // A user-given name still wins over both.
        tab.name = Some("My tab".to_string());
        assert_eq!(tab.display_title(), "My tab");
    }

    #[test]
    fn dates_are_utc_and_stable() {
        assert_eq!(format_date(Some(0)), "1970-01-01 00:00");
        assert_eq!(format_date(None), "—");
    }

    #[test]
    fn folders_sort_first_and_filters_apply() {
        let listing = DirListing {
            path: "C:\\test".into(),
            parent: None,
            entries: vec![
                entry("beta.txt", EntryKind::File, 2),
                entry("Alpha", EntryKind::Directory, 0),
                entry("gamma.rs", EntryKind::File, 3),
            ],
            read_errors: 0,
        };
        let all = visible_entries(Some(&listing), true, "", SortKey::Name, 1);
        assert_eq!(
            all.iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Alpha", "beta.txt", "gamma.rs"]
        );
        let filtered = visible_entries(Some(&listing), true, "ga", SortKey::Name, 1);
        assert_eq!(
            filtered
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            vec!["gamma.rs"]
        );
    }

    #[test]
    fn grouping_inserts_headings_and_keeps_every_entry() {
        let entries = vec![
            entry("Alpha", EntryKind::Directory, 0),
            entry("beta.txt", EntryKind::File, 2),
            entry("gamma.rs", EntryKind::File, 3),
        ];
        let rows = grouped_rows(&entries, GroupBy::Type);
        assert_eq!(
            rows[0],
            Row::Group {
                label: "Folders".into(),
                count: 1
            }
        );
        assert_eq!(rows[1], Row::Entry { index: 0 });
        let labels: Vec<&str> = rows
            .iter()
            .filter_map(|row| match row {
                Row::Group { label, .. } => Some(label.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(labels, vec!["Folders", "RS files", "TXT files"]);
        assert_eq!(
            rows.iter()
                .filter(|row| matches!(row, Row::Entry { .. }))
                .count(),
            3
        );
        let flat = grouped_rows(&entries, GroupBy::None);
        assert_eq!(flat.len(), 3);
        assert!(flat.iter().all(|row| matches!(row, Row::Entry { .. })));
    }

    #[test]
    fn compare_reports_only_both_and_changed_names() {
        let left = vec![
            entry("same.txt", EntryKind::File, 5),
            entry("moved.txt", EntryKind::File, 5),
            entry("grown.txt", EntryKind::File, 9),
        ];
        let right = vec![
            entry("same.txt", EntryKind::File, 5),
            entry("grown.txt", EntryKind::File, 3),
            entry("new.txt", EntryKind::File, 1),
        ];
        let rows = compare_listings(&left, &right);
        let kinds: Vec<(&str, &CompareKind)> = rows
            .iter()
            .map(|row| (row.name.as_str(), &row.kind))
            .collect();
        assert_eq!(
            kinds,
            vec![
                ("grown.txt", &CompareKind::Different("size".into())),
                ("moved.txt", &CompareKind::LeftOnly),
                ("new.txt", &CompareKind::RightOnly),
                ("same.txt", &CompareKind::Same),
            ]
        );
    }

    #[test]
    fn size_groups_rank_small_to_huge() {
        let entries = vec![
            entry("big.bin", EntryKind::File, 512 * 1024 * 1024),
            entry("small.txt", EntryKind::File, 10),
            entry("empty.txt", EntryKind::File, 0),
        ];
        let rows = grouped_rows(&entries, GroupBy::Size);
        let labels: Vec<&str> = rows
            .iter()
            .filter_map(|row| match row {
                Row::Group { label, .. } => Some(label.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            labels,
            vec!["Empty", "Small (under 1 MB)", "Huge (over 256 MB)"]
        );
    }
}
