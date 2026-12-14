use std::path::{Path, PathBuf};
use std::sync::Arc;

use dfe_core::{
    DriveInfo, DriveKind, EntryInfo, EntryKind, InstallScope, InstalledApp, LeftoverKind,
    LeftoverReport, Location,
};
use gpui::{
    Animation, AnimationExt, AnyElement, ClickEvent, Context, Div, ElementId, FocusHandle,
    FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement, Render, ScrollStrategy,
    SharedString,
    SpringAnimation, Stateful, StatefulInteractiveElement, Styled, Task, UniformListScrollHandle,
    Window, deferred, div, ease_out_quint, millis, prelude::*, px, relative, rgb, rgba, spring,
    uniform_list,
};

use dfe_vfs::{
    ScanNode, ScanResult, delete_registry_key, installed_apps, scan, scan_leftovers,
};

use crate::icons;
use crate::state::{
    SortKey, Tab, ViewMode, format_bytes, format_date, initial_state, split_path, visible_entries,
};
use crate::{theme, ui};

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
    Delete,
    Copy,
    Cut,
    Paste,
    QuickLook,
    Terminal,
    DiskUsage,
    Uninstaller,
}

#[derive(Clone)]
struct PaletteItem {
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum QuickFilter {
    All,
    Folders,
    Files,
    Archives,
    Media,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppPage {
    Explorer,
    Uninstaller,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppChip {
    All,
    Large,
    User,
    Machine,
}

#[derive(Clone, Copy)]
enum NavAction {
    Explorer,
    Disk,
    Media,
    Uninstaller,
}

impl QuickFilter {
    fn label(self) -> &'static str {
        match self {
            QuickFilter::All => "All",
            QuickFilter::Folders => "Folders",
            QuickFilter::Files => "Files",
            QuickFilter::Archives => "Archives",
            QuickFilter::Media => "Media",
        }
    }

    fn matches(self, entry: &EntryInfo) -> bool {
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileClipboardMode {
    Copy,
    Cut,
}

#[derive(Clone)]
struct FileClipboard {
    paths: Vec<String>,
    mode: FileClipboardMode,
}

#[derive(Clone)]
struct QuickLook {
    entry: EntryInfo,
    body: QuickLookBody,
}

#[derive(Clone)]
struct ContextMenuState {
    x: f32,
    y: f32,
    has_target: bool,
}

#[derive(Clone, Copy)]
enum ContextAction {
    Open,
    QuickLook,
    Rename,
    Copy,
    Cut,
    Paste,
    Delete,
    CopyPath,
    Reveal,
    NewFolder,
    Terminal,
    Refresh,
}

#[derive(Clone)]
enum QuickLookBody {
    Text(String),
    Folder,
    Binary,
    Error(String),
}

// One source of truth for the file table columns, shared by header and rows.
const COL_MODIFIED: f32 = 148.;
const COL_TYPE: f32 = 118.;
const COL_SIZE: f32 = 90.;

pub struct ExplorerApp {
    focus: FocusHandle,
    tabs: Vec<Tab>,
    active: usize,
    drives: Vec<DriveInfo>,
    locations: Vec<Location>,
    sort_key: SortKey,
    sort_dir: i8,
    view: ViewMode,
    show_hidden: bool,
    filter: String,
    filter_editing: bool,
    quick_filter: QuickFilter,
    selection: Vec<String>,
    anchor: Option<usize>,
    details_open: bool,
    palette_open: bool,
    palette_query: String,
    palette_active: usize,
    sort_menu_open: bool,
    name_edit: Option<NameEdit>,
    file_clipboard: Option<FileClipboard>,
    quick_look: Option<QuickLook>,
    context_menu: Option<ContextMenuState>,
    page: AppPage,
    apps: Vec<InstalledApp>,
    apps_loaded: bool,
    apps_filter: String,
    apps_filter_editing: bool,
    apps_chip: AppChip,
    app_selection: Vec<String>,
    app_active: Option<String>,
    app_task: Option<Task<()>>,
    leftover: Option<LeftoverReport>,
    leftover_scanning: bool,
    leftover_task: Option<Task<()>>,
    confirm_registry: bool,
    scan_open: bool,
    scan_running: bool,
    scan: Option<ScanResult>,
    scan_task: Option<Task<()>>,
    path_editing: bool,
    path_draft: String,
    visible: Arc<Vec<EntryInfo>>,
    scroll: UniformListScrollHandle,
    notice: Option<String>,
}

impl ExplorerApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let (drives, locations, _start, tab) = initial_state();
        let visible = Arc::new(visible_entries(
            tab.listing.as_ref(),
            false,
            "",
            SortKey::Name,
            1,
        ));
        Self {
            focus,
            tabs: vec![tab],
            active: 0,
            drives,
            locations,
            sort_key: SortKey::Name,
            sort_dir: 1,
            view: ViewMode::Grid,
            show_hidden: false,
            filter: String::new(),
            filter_editing: false,
            quick_filter: QuickFilter::All,
            selection: Vec::new(),
            anchor: None,
            details_open: false,
            palette_open: false,
            palette_query: String::new(),
            palette_active: 0,
            sort_menu_open: false,
            name_edit: None,
            file_clipboard: None,
            quick_look: None,
            context_menu: None,
            page: AppPage::Explorer,
            apps: Vec::new(),
            apps_loaded: false,
            apps_filter: String::new(),
            apps_filter_editing: false,
            apps_chip: AppChip::All,
            app_selection: Vec::new(),
            app_active: None,
            app_task: None,
            leftover: None,
            leftover_scanning: false,
            leftover_task: None,
            confirm_registry: false,
            scan_open: false,
            scan_running: false,
            scan: None,
            scan_task: None,
            path_editing: false,
            path_draft: String::new(),
            visible,
            scroll: UniformListScrollHandle::new(),
            notice: None,
        }
    }

    fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    fn current_path(&self) -> String {
        self.tab().current_path().to_string()
    }

    fn refresh_visible(&mut self) {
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
        self.visible = Arc::new(entries);
    }

    fn selected_entry(&self) -> Option<&EntryInfo> {
        let selected = self.selection.last()?;
        self.visible.iter().find(|entry| &entry.path == selected)
    }

    fn selected_index(&self) -> Option<usize> {
        let selected = self.selection.last()?;
        self.visible.iter().position(|entry| &entry.path == selected)
    }

    fn clear_selection(&mut self) {
        self.selection.clear();
        self.anchor = None;
    }

    fn select_only(&mut self, index: usize) {
        self.selection = vec![self.visible[index].path.clone()];
        self.anchor = Some(index);
    }

    fn select_click(&mut self, index: usize, path: String, modifiers: gpui::Modifiers) {
        if modifiers.shift {
            let anchor = self.anchor.unwrap_or(index);
            let (start, end) = if anchor <= index {
                (anchor, index)
            } else {
                (index, anchor)
            };
            let mut paths: Vec<String> = self.visible[start..=end]
                .iter()
                .map(|entry| entry.path.clone())
                .collect();
            if let Some(position) = paths.iter().position(|selected| selected == &path) {
                let clicked = paths.remove(position);
                paths.push(clicked);
            }
            self.selection = paths;
        } else if modifiers.control || modifiers.platform {
            if let Some(position) = self.selection.iter().position(|selected| selected == &path) {
                self.selection.remove(position);
            } else {
                self.selection.push(path);
            }
            self.anchor = Some(index);
        } else {
            self.selection = vec![path];
            self.anchor = Some(index);
        }
    }

    fn navigate(&mut self, path: String, cx: &mut Context<Self>) {
        self.tab_mut().navigate(path);
        self.after_navigation(cx);
    }

    fn after_navigation(&mut self, cx: &mut Context<Self>) {
        self.clear_selection();
        self.filter.clear();
        self.filter_editing = false;
        self.quick_filter = QuickFilter::All;
        self.path_editing = false;
        self.sort_menu_open = false;
        self.notice = None;
        self.refresh_visible();
        cx.notify();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        self.tab_mut().back();
        self.after_navigation(cx);
    }

    fn forward(&mut self, cx: &mut Context<Self>) {
        self.tab_mut().forward();
        self.after_navigation(cx);
    }

    fn up(&mut self, cx: &mut Context<Self>) {
        self.tab_mut().up();
        self.after_navigation(cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let _ = self.tab_mut().load();
        self.refresh_visible();
        cx.notify();
    }

    fn new_tab(&mut self, cx: &mut Context<Self>) {
        let path = self.current_path();
        let mut tab = Tab::new(path);
        let _ = tab.load();
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        self.clear_selection();
        self.refresh_visible();
        cx.notify();
    }

    fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.tabs.len() <= 1 || index >= self.tabs.len() {
            return;
        }
        self.tabs.remove(index);
        if index < self.active {
            self.active -= 1;
        } else if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        }
        self.clear_selection();
        self.refresh_visible();
        cx.notify();
    }

    fn activate_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.tabs.len() {
            self.active = index;
            self.clear_selection();
            self.refresh_visible();
            cx.notify();
        }
    }

    fn cycle_tab(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.tabs.len() <= 1 {
            return;
        }
        let len = self.tabs.len() as isize;
        let next = (self.active as isize + delta).rem_euclid(len) as usize;
        self.activate_tab(next, cx);
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.visible.is_empty() {
            return;
        }
        let next = match self.selected_index() {
            Some(index) => {
                (index as isize + delta).clamp(0, self.visible.len() as isize - 1) as usize
            }
            None => {
                if delta >= 0 {
                    0
                } else {
                    self.visible.len() - 1
                }
            }
        };
        self.select_only(next);
        self.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn select_edge(&mut self, first: bool, cx: &mut Context<Self>) {
        if self.visible.is_empty() {
            return;
        }
        let index = if first { 0 } else { self.visible.len() - 1 };
        self.select_only(index);
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn jump_to_letter(&mut self, needle: &str, cx: &mut Context<Self>) {
        if self.visible.is_empty() {
            return;
        }
        let needle = needle.to_lowercase();
        let start = self
            .selected_index()
            .map(|index| index + 1)
            .unwrap_or(0);
        let len = self.visible.len();
        let found = (0..len)
            .map(|offset| (start + offset) % len)
            .find(|&index| self.visible[index].name.to_lowercase().starts_with(&needle));
        if let Some(index) = found {
            self.select_only(index);
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn open_entry(&mut self, entry: EntryInfo, cx: &mut Context<Self>) {
        if entry.kind == EntryKind::Directory {
            self.navigate(entry.path, cx);
        } else {
            open_path(&entry.path);
            cx.notify();
        }
    }

    fn open_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(index) = self.selected_index() {
            let entry = self.visible[index].clone();
            self.open_entry(entry, cx);
        }
    }

    fn toggle_sort(&mut self, key: SortKey) {
        if self.sort_key == key {
            self.sort_dir = -self.sort_dir;
        } else {
            self.sort_key = key;
            self.sort_dir = 1;
        }
        self.refresh_visible();
    }

    fn choose_sort(&mut self, key: SortKey, cx: &mut Context<Self>) {
        if self.sort_key == key {
            self.sort_dir = -self.sort_dir;
        } else {
            self.sort_key = key;
            self.sort_dir = 1;
        }
        self.sort_menu_open = false;
        self.refresh_visible();
        cx.notify();
    }

    fn sort_label(&self) -> &'static str {
        match self.sort_key {
            SortKey::Name => "Name",
            SortKey::Modified => "Modified",
            SortKey::Type => "Type",
            SortKey::Size => "Size",
        }
    }

    fn sort_menu_item(
        &mut self,
        key: SortKey,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.sort_key == key;
        let arrow = if active {
            if self.sort_dir > 0 {
                icons::CHEVRON_UP
            } else {
                icons::CHEVRON_DOWN
            }
        } else {
            icons::CHEVRON_RIGHT
        };
        div()
            .id(("sort-item", key as usize))
            .h(px(32.))
            .px_2()
            .rounded(px(theme::RADIUS_SM))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_size(px(theme::FONT_UI))
            .text_color(if active {
                rgb(theme::TEXT)
            } else {
                rgb(theme::TEXT_SOFT)
            })
            .when(active, |item| item.bg(rgba(theme::ACCENT_WASH)))
            .when(!active, |item| {
                item.hover(|style| style.bg(rgba(theme::HOVER)))
            })
            .active(|style| style.opacity(0.8))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.choose_sort(key, cx);
            }))
            .child(icons::icon(
                arrow,
                12.,
                if active {
                    theme::ACCENT_SOFT
                } else {
                    theme::FAINT
                },
            ))
            .child(label)
    }

    fn sort_menu(&mut self, cx: &mut Context<Self>) -> Div {
        let direction_icon = if self.sort_dir > 0 {
            icons::CHEVRON_UP
        } else {
            icons::CHEVRON_DOWN
        };
        let direction_label = if self.sort_dir > 0 {
            "Ascending"
        } else {
            "Descending"
        };
        div()
            .absolute()
            .top(px(theme::TAB_STRIP_H
                + theme::ADDRESS_BAR_H
                + theme::COMMAND_BAR_H
                - 8.))
            .left(px(12.))
            .w(px(220.))
            .p_1()
            .rounded(px(theme::RADIUS_LG))
            .border_1()
            .border_color(rgba(theme::BORDER_STRONG))
            .bg(rgb(theme::POPOVER))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(self.sort_menu_item(SortKey::Name, "Name", cx))
            .child(self.sort_menu_item(SortKey::Modified, "Date modified", cx))
            .child(self.sort_menu_item(SortKey::Type, "Type", cx))
            .child(self.sort_menu_item(SortKey::Size, "Size", cx))
            .child(div().my_1().h(px(1.)).bg(rgba(theme::BORDER_SOFT)))
            .child(
                div()
                    .id("sort-direction")
                    .h(px(32.))
                    .px_2()
                    .rounded(px(theme::RADIUS_SM))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::TEXT_SOFT))
                    .hover(|style| style.bg(rgba(theme::HOVER)))
                    .active(|style| style.opacity(0.8))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.sort_dir = -this.sort_dir;
                        this.sort_menu_open = false;
                        this.refresh_visible();
                        cx.notify();
                    }))
                    .child(icons::icon(direction_icon, 12., theme::FAINT))
                    .child(direction_label),
            )
    }

    fn sort_overlay(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .child(
                div()
                    .id("sort-scrim")
                    .absolute()
                    .top(px(0.))
                    .left(px(0.))
                    .size_full()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.sort_menu_open = false;
                        cx.notify();
                    })),
            )
            .child(self.sort_menu(cx))
    }

    fn begin_path_edit(&mut self, cx: &mut Context<Self>) {
        self.path_editing = true;
        self.path_draft = self.current_path();
        self.filter_editing = false;
        cx.notify();
    }

    fn commit_path(&mut self, cx: &mut Context<Self>) {
        let value = self.path_draft.trim().to_string();
        self.path_editing = false;
        if value.is_empty() {
            cx.notify();
        } else {
            self.navigate(value, cx);
        }
    }

    fn copy_path(&mut self, path: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(path.clone()));
        self.notice = Some(format!("Copied {}", path));
        cx.notify();
    }

    fn begin_rename(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry().cloned() else {
            return;
        };
        self.name_edit = Some(NameEdit {
            path: entry.path,
            draft: entry.name,
        });
        self.sort_menu_open = false;
        self.path_editing = false;
        self.filter_editing = false;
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
        let old = std::path::Path::new(&edit.path);
        let Some(parent) = old.parent() else {
            cx.notify();
            return;
        };
        let target = parent.join(&draft);
        if target != old {
            match std::fs::rename(old, &target) {
                Ok(()) => {
                    self.selection = vec![target.to_string_lossy().to_string()];
                    self.anchor = None;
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
        let base = self.current_path();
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
                let path = path.to_string_lossy().to_string();
                self.selection = vec![path.clone()];
                self.anchor = None;
                self.name_edit = Some(NameEdit { path, draft: name });
                self.notice = Some("Folder created".to_string());
            }
            Err(error) => {
                self.notice = Some(format!("Could not create folder: {error}"));
            }
        }
        cx.notify();
    }

    fn delete_selected(&mut self, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            return;
        }
        let index = self.selected_index().unwrap_or(0);
        let paths = self.selection.clone();
        let mut deleted = 0;
        let mut failed = 0;
        for path in &paths {
            match trash::delete(path) {
                Ok(()) => deleted += 1,
                Err(_) => failed += 1,
            }
        }
        let _ = self.tab_mut().load();
        self.refresh_visible();
        if self.visible.is_empty() {
            self.clear_selection();
        } else {
            let next = index.min(self.visible.len() - 1);
            self.select_only(next);
        }
        self.notice = Some(if failed == 0 {
            format!("Moved {deleted} item(s) to the Recycle Bin")
        } else {
            format!("Moved {deleted}, {failed} failed")
        });
        cx.notify();
    }

    fn empty_action(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.filter.is_empty() {
            ui::pill_button("empty-new-folder", "New folder", icons::PLUS)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.new_folder(cx)))
                .into_any_element()
        } else {
            ui::pill_button("empty-clear-search", "Clear search", icons::X)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.filter.clear();
                    this.refresh_visible();
                    cx.notify();
                }))
                .into_any_element()
        }
    }

    fn copy_selection(&mut self, cut: bool, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            return;
        }
        let paths = self.selection.clone();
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
        let Some(clipboard) = self.file_clipboard.clone() else {
            self.notice = Some("Nothing to paste".to_string());
            cx.notify();
            return;
        };
        let target_dir = PathBuf::from(self.current_path());
        if clipboard.mode == FileClipboardMode::Cut
            && clipboard.paths.len() == 1
            && Path::new(&clipboard.paths[0]).parent() == Some(target_dir.as_path())
        {
            self.notice = Some("Already in this folder".to_string());
            cx.notify();
            return;
        }
        let mut done = 0;
        let mut failed = 0;
        for source in &clipboard.paths {
            let source_path = Path::new(source);
            let Some(name) = source_path.file_name().and_then(|name| name.to_str()) else {
                failed += 1;
                continue;
            };
            let target = unique_target(&target_dir, name, source_path.is_dir());
            let result = match clipboard.mode {
                FileClipboardMode::Copy => copy_path(source_path, &target),
                FileClipboardMode::Cut => move_path(source_path, &target),
            };
            match result {
                Ok(()) => done += 1,
                Err(_) => failed += 1,
            }
        }
        if clipboard.mode == FileClipboardMode::Cut && failed == 0 {
            self.file_clipboard = None;
        }
        let _ = self.tab_mut().load();
        self.refresh_visible();
        self.notice = Some(if failed == 0 {
            format!("Pasted {done} item(s)")
        } else {
            format!("Pasted {done}, {failed} failed")
        });
        cx.notify();
    }

    fn open_terminal(&mut self, cx: &mut Context<Self>) {
        let path = self.current_path();
        open_terminal_at(&path);
        self.notice = Some(format!("Opened a terminal in {path}"));
        cx.notify();
    }

    fn ensure_apps(&mut self) {
        if !self.apps_loaded {
            self.apps = installed_apps();
            self.apps_loaded = true;
        }
    }

    fn set_page(&mut self, page: AppPage, cx: &mut Context<Self>) {
        self.page = page;
        self.apps_filter_editing = false;
        self.filter_editing = false;
        self.path_editing = false;
        self.palette_open = false;
        self.sort_menu_open = false;
        self.context_menu = None;
        self.quick_look = None;
        self.scan_open = false;
        if page == AppPage::Uninstaller {
            self.ensure_apps();
        }
        cx.notify();
    }

    fn refresh_apps(&mut self, cx: &mut Context<Self>) {
        self.apps = installed_apps();
        self.apps_loaded = true;
        self.app_selection.clear();
        self.app_active = None;
        cx.notify();
    }

    fn filtered_apps(&self) -> Vec<InstalledApp> {
        let needle = self.apps_filter.trim().to_lowercase();
        self.apps
            .iter()
            .filter(|app| {
                if !needle.is_empty() {
                    let haystack = format!(
                        "{} {} {}",
                        app.name,
                        app.publisher.clone().unwrap_or_default(),
                        app.version.clone().unwrap_or_default()
                    )
                    .to_lowercase();
                    if !haystack.contains(&needle) {
                        return false;
                    }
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

    fn uninstall_ids(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        if self.app_task.is_some() {
            self.notice = Some("An uninstall is already running".to_string());
            cx.notify();
            return;
        }
        let commands: Vec<String> = ids
            .iter()
            .filter_map(|id| {
                self.apps
                    .iter()
                    .find(|app| &app.id == id)
                    .and_then(|app| app.uninstall_command(true))
            })
            .collect();
        if commands.is_empty() {
            self.notice = Some("No uninstaller is registered for that selection".to_string());
            cx.notify();
            return;
        }
        let count = commands.len();
        self.notice = Some(format!("Running {count} uninstaller(s)…"));
        self.app_task = Some(cx.spawn(async move |this, cx| {
            let mut failed = 0;
            for command in commands {
                let ok = cx
                    .background_spawn(async move {
                        #[cfg(windows)]
                        {
                            std::process::Command::new("cmd")
                                .arg("/C")
                                .arg(&command)
                                .status()
                                .map(|status| status.success())
                                .unwrap_or(false)
                        }
                        #[cfg(not(windows))]
                        {
                            let _ = &command;
                            false
                        }
                    })
                    .await;
                if !ok {
                    failed += 1;
                }
            }
            this.update(cx, |this, cx| {
                this.notice = Some(if failed == 0 {
                    format!("Uninstalled {count} app(s)")
                } else {
                    format!("{failed} of {count} uninstallers did not finish cleanly")
                });
                this.app_task = None;
                this.refresh_apps(cx);
            })
            .ok();
        }));
        cx.notify();
    }

    fn inspect_app(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(app) = self.apps.iter().find(|app| app.id == id).cloned() else {
            return;
        };
        self.app_active = Some(id);
        self.leftover = None;
        self.leftover_scanning = true;
        self.confirm_registry = false;
        self.leftover_task = Some(cx.spawn(async move |this, cx| {
            let report = cx.background_spawn(async move { scan_leftovers(&app) }).await;
            this.update(cx, |this, cx| {
                this.leftover = Some(report);
                this.leftover_scanning = false;
                this.leftover_task = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn clean_leftovers(&mut self, cx: &mut Context<Self>) {
        let Some(report) = self.leftover.clone() else {
            return;
        };
        let mut removed = 0;
        let mut failed = 0;
        for item in report
            .items
            .iter()
            .filter(|item| item.kind == LeftoverKind::File)
        {
            match trash::delete(&item.path) {
                Ok(()) => removed += 1,
                Err(_) => failed += 1,
            }
        }
        self.notice = Some(if failed == 0 {
            format!("Moved {removed} leftover item(s) to the Recycle Bin")
        } else {
            format!("Moved {removed}, {failed} failed")
        });
        if let Some(id) = self.app_active.clone() {
            self.inspect_app(id, cx);
        }
        cx.notify();
    }

    fn app_row(
        &mut self,
        app: &InstalledApp,
        index: usize,
        selected: bool,
        active: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (tone, ink) = app_tone(index);
        let meta = app_meta(app);
        let name = app.name.clone();
        let row_id = app.id.clone();
        let check_id = app.id.clone();
        let inspect_id = app.id.clone();
        let uninstall_id = app.id.clone();
        let can_uninstall =
            app.uninstall_string.is_some() || app.quiet_uninstall_string.is_some();

        div()
            .id(("app-row", index))
            .rounded(px(theme::RADIUS_XL))
            .border_1()
            .border_color(if selected || active {
                rgba(theme::accent_alpha(0x40))
            } else {
                rgba(theme::BORDER_SOFT)
            })
            .bg(if selected {
                rgba(theme::ACCENT_WASH)
            } else {
                rgb(theme::WINDOW)
            })
            .p_4()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::RAISED_HOVER)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.inspect_app(row_id.clone(), cx);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .min_w_0()
                    .child(
                        div()
                            .id(("app-check", index))
                            .size(px(18.))
                            .rounded(px(theme::RADIUS_XS))
                            .border_1()
                            .border_color(if selected {
                                rgb(theme::ACCENT)
                            } else {
                                rgba(theme::BORDER_STRONG)
                            })
                            .bg(if selected {
                                rgb(theme::ACCENT)
                            } else {
                                rgba(0x00000000)
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                if let Some(position) =
                                    this.app_selection.iter().position(|id| id == &check_id)
                                {
                                    this.app_selection.remove(position);
                                } else {
                                    this.app_selection.push(check_id.clone());
                                }
                                cx.notify();
                            }))
                            .when(selected, |check| {
                                check.child(icons::icon(icons::CHECK, 12., theme::ON_ACCENT))
                            }),
                    )
                    .child(
                        div()
                            .size(px(44.))
                            .flex_none()
                            .rounded(px(theme::RADIUS_LG))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(tone))
                            .child(icons::icon(icons::PACKAGE, 22., ink)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(theme::FONT_TITLE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT))
                                    .child(name),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(theme::FONT_META))
                                    .text_color(rgb(theme::MUTED))
                                    .child(meta),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_none()
                    .child(
                        ui::pill_button(("app-inspect", index), "Inspect", icons::SEARCH).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.inspect_app(inspect_id.clone(), cx);
                            }),
                        ),
                    )
                    .child(
                        div()
                            .id(("app-uninstall", index))
                            .h(px(28.))
                            .px_3()
                            .rounded_full()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_size(px(theme::FONT_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .when(can_uninstall, |button| {
                                button
                                    .cursor_pointer()
                                    .text_color(rgb(theme::ACCENT))
                                    .bg(rgba(theme::ACCENT_WASH))
                                    .hover(|style| style.bg(rgba(theme::accent_alpha(0x24))))
                                    .active(|style| style.opacity(0.8))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.uninstall_ids(vec![uninstall_id.clone()], cx);
                                    }))
                            })
                            .when(!can_uninstall, |button| {
                                button
                                    .text_color(rgb(theme::FAINT))
                                    .bg(rgba(theme::BORDER_SOFT))
                            })
                            .child(icons::icon(
                                icons::TRASH_2,
                                13.,
                                if can_uninstall {
                                    theme::ACCENT
                                } else {
                                    theme::FAINT
                                },
                            ))
                            .child("Uninstall"),
                    ),
            )
    }

    fn app_chip_row(&mut self, cx: &mut Context<Self>) -> Div {
        let chips = [
            (AppChip::All, format!("All Apps ({})", self.apps.len())),
            (AppChip::Large, "Large > 1 GB".to_string()),
            (AppChip::User, "Per-user".to_string()),
            (AppChip::Machine, "Machine-wide".to_string()),
        ];
        let mut row = div().flex_none().flex().items_center().gap_2();
        for (index, (chip, label)) in chips.into_iter().enumerate() {
            let active = self.apps_chip == chip;
            row = row.child(
                div()
                    .id(("app-chip", index))
                    .h(px(28.))
                    .px_3()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(theme::FONT_UI))
                    .font_weight(FontWeight::MEDIUM)
                    .when(active, |pill| {
                        pill.bg(rgb(theme::ACCENT))
                            .text_color(rgb(theme::ON_ACCENT))
                    })
                    .when(!active, |pill| {
                        pill.border_1()
                            .border_color(rgba(theme::BORDER))
                            .text_color(rgb(theme::MUTED))
                            .hover(|style| style.bg(rgba(theme::HOVER)))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.apps_chip = chip;
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        row
    }

    fn app_search(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let editing = self.apps_filter_editing;
        let empty = self.apps_filter.is_empty();
        let text = if empty {
            "Filter apps…".to_string()
        } else {
            self.apps_filter.clone()
        };
        div()
            .id("apps-search")
            .w(px(230.))
            .h(px(theme::ADDRESS_FIELD_H))
            .rounded_full()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .border_1()
            .border_color(if editing {
                rgba(theme::accent_alpha(0x66))
            } else {
                rgba(theme::BORDER)
            })
            .bg(if editing {
                rgba(theme::ACCENT_WASH)
            } else {
                rgb(theme::RAISED)
            })
            .cursor_pointer()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.apps_filter_editing = true;
                cx.notify();
            }))
            .child(icons::icon(
                icons::SEARCH,
                15.,
                if editing {
                    theme::ACCENT
                } else {
                    theme::MUTED
                },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(theme::FONT_BODY))
                    .text_color(if empty {
                        rgb(theme::FAINT)
                    } else {
                        rgb(theme::TEXT)
                    })
                    .child(text),
            )
            .when(editing, |input| {
                input.child(div().w(px(1.)).h(px(14.)).bg(rgb(theme::ACCENT)))
            })
            .when(!empty, |input| {
                input.child(
                    div()
                        .id("apps-search-clear")
                        .size(px(18.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgba(theme::HOVER_STRONG)))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.apps_filter.clear();
                            cx.notify();
                        }))
                        .child(icons::icon(icons::X, 12., theme::MUTED)),
                )
            })
    }

    fn batch_button(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let count = self.app_selection.len();
        div()
            .id("apps-batch")
            .h(px(theme::ADDRESS_FIELD_H))
            .px_4()
            .rounded_full()
            .flex()
            .items_center()
            .gap_2()
            .text_size(px(theme::FONT_UI))
            .font_weight(FontWeight::SEMIBOLD)
            .when(count > 0, |button| {
                button
                    .bg(rgb(theme::ACCENT))
                    .text_color(rgb(theme::ON_ACCENT))
                    .cursor_pointer()
                    .hover(|style| style.opacity(0.9))
                    .active(|style| style.opacity(0.8))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let ids = this.app_selection.clone();
                        this.uninstall_ids(ids, cx);
                    }))
            })
            .when(count == 0, |button| {
                button
                    .bg(rgba(theme::BORDER_SOFT))
                    .text_color(rgb(theme::FAINT))
            })
            .child(format!("Batch Remove ({count})"))
    }

    fn clean_registry(&mut self, cx: &mut Context<Self>) {
        let Some(report) = self.leftover.clone() else {
            return;
        };
        if !self.confirm_registry {
            self.confirm_registry = true;
            cx.notify();
            return;
        }
        let keys: Vec<String> = report
            .items
            .iter()
            .filter(|item| item.kind == LeftoverKind::Registry)
            .map(|item| item.path.clone())
            .collect();
        let mut removed = 0;
        let mut failed = 0;
        for key in &keys {
            match delete_registry_key(key) {
                Ok(()) => removed += 1,
                Err(_) => failed += 1,
            }
        }
        self.confirm_registry = false;
        self.notice = Some(if failed == 0 {
            format!("Removed {removed} registry key(s)")
        } else {
            format!("Removed {removed} registry key(s), {failed} failed (try running as administrator)")
        });
        if let Some(id) = self.app_active.clone() {
            self.inspect_app(id, cx);
        }
        cx.notify();
    }

    fn active_app_details(&mut self, cx: &mut Context<Self>) -> Div {
        let Some(app) = self
            .app_active
            .as_ref()
            .and_then(|id| self.apps.iter().find(|app| &app.id == id))
            .cloned()
        else {
            return div();
        };
        let command = app
            .uninstall_command(false)
            .unwrap_or_else(|| "No uninstaller registered".to_string());
        let active_id = self.app_active.clone();
        let confirm_registry = self.confirm_registry;
        let report = self
            .leftover
            .clone()
            .filter(|report| active_id.as_deref() == Some(report.app_id.as_str()));
        div()
            .flex_none()
            .rounded(px(theme::RADIUS_LG))
            .border_1()
            .border_color(rgba(theme::BORDER))
            .bg(rgb(theme::WINDOW))
            .p_4()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(px(theme::FONT_TINY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::ACCENT))
                    .child(format!("INSPECTING · {}", app.name.to_uppercase())),
            )
            .child(
                div()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::MUTED))
                    .child(format!(
                        "{} · {} · {}",
                        app.publisher
                            .clone()
                            .unwrap_or_else(|| "Unknown publisher".into()),
                        app.version.clone().unwrap_or_else(|| "no version".into()),
                        match app.scope {
                            InstallScope::Machine => "machine",
                            InstallScope::User => "current user",
                        }
                    )),
            )
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::FAINT))
                    .truncate()
                    .child(format!(
                        "install: {}",
                        app.install_location
                            .clone()
                            .unwrap_or_else(|| "not declared".into())
                    )),
            )
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::FAINT))
                    .truncate()
                    .child(format!("uninstall: {command}")),
            )
            .when(self.leftover_scanning, |card| {
                card.child(
                    div()
                        .pt_1()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::FAINT))
                        .child(icons::icon(icons::SEARCH, 12., theme::FAINT))
                        .child("Scanning leftovers…"),
                )
            })
            .when_some(report, |card, report| {
                let registry = report
                    .items
                    .iter()
                    .filter(|item| item.kind == LeftoverKind::Registry)
                    .count();
                card.child(
                    div()
                        .pt_2()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(theme::FONT_TINY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme::ACCENT))
                                        .child(format!(
                                            "LEFTOVERS · {} ITEMS",
                                            report.items.len()
                                        )),
                                )
                                .child(
                                    div()
                                        .font_features(ui::tnum())
                                        .text_size(px(theme::FONT_TINY))
                                        .text_color(rgb(theme::MUTED))
                                        .child(format_bytes(report.total_size)),
                                ),
                        )
                        .child(
                            div()
                                .id("leftover-list")
                                .max_h(px(126.))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .children(report.items.iter().take(24).map(|item| {
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .py_0p5()
                                        .child(icons::icon(
                                            if item.kind == LeftoverKind::Registry {
                                                icons::DATABASE
                                            } else {
                                                icons::FOLDER
                                            },
                                            12.,
                                            theme::FAINT,
                                        ))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::FONT_TINY))
                                                .text_color(rgb(theme::MUTED))
                                                .child(item.path.clone()),
                                        )
                                        .when(item.kind == LeftoverKind::File, |row| {
                                            row.child(
                                                div()
                                                    .font_features(ui::tnum())
                                                    .text_size(px(theme::FONT_TINY))
                                                    .text_color(rgb(theme::FAINT))
                                                    .child(format_bytes(item.size)),
                                            )
                                        })
                                        .child(confidence_badge(item.confidence))
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().flex_1())
                                .when(registry > 0, |row| {
                                    row.child(
                                        div()
                                            .id("clean-registry")
                                            .h(px(28.))
                                            .px_3()
                                            .rounded_full()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .cursor_pointer()
                                            .text_size(px(theme::FONT_UI))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(if confirm_registry {
                                                theme::ROSE
                                            } else {
                                                theme::ACCENT
                                            }))
                                            .bg(rgba(if confirm_registry {
                                                theme::accent_alpha(0x24)
                                            } else {
                                                theme::ACCENT_WASH
                                            }))
                                            .hover(|style| {
                                                style.bg(rgba(theme::accent_alpha(0x24)))
                                            })
                                            .active(|style| style.opacity(0.8))
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _, cx| {
                                                    this.clean_registry(cx);
                                                },
                                            ))
                                            .child(icons::icon(
                                                icons::DATABASE,
                                                13.,
                                                if confirm_registry {
                                                    theme::ROSE
                                                } else {
                                                    theme::ACCENT
                                                },
                                            ))
                                            .child(if confirm_registry {
                                                format!("Confirm {registry} key(s)")
                                            } else {
                                                "Remove registry keys".to_string()
                                            }),
                                    )
                                })
                                .child(
                                    ui::pill_button(
                                        "clean-leftovers",
                                        "Clean files",
                                        icons::TRASH_2,
                                    )
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.clean_leftovers(cx);
                                    })),
                                ),
                        ),
                )
            })
    }

    fn uninstaller_view(&mut self, cx: &mut Context<Self>) -> Div {
        let apps = self.filtered_apps();
        let shown = apps.len();
        let mut list = div()
            .id("apps-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2()
            .pb_3();
        if apps.is_empty() {
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .py_8()
                    .text_size(px(theme::FONT_BODY))
                    .text_color(rgb(theme::FAINT))
                    .child(icons::icon(icons::PACKAGE, 24., theme::FAINT))
                    .child("No apps match this filter"),
            );
        }
        for (index, app) in apps.into_iter().enumerate() {
            let selected = self.app_selection.iter().any(|id| id == &app.id);
            let active = self.app_active.as_deref() == Some(app.id.as_str());
            list = list.child(self.app_row(&app, index, selected, active, cx));
        }

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_4()
            .px_6()
            .pt_5()
            .pb_4()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_family(theme::DISPLAY_FONT)
                                    .text_size(px(theme::FONT_DISPLAY))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT))
                                    .truncate()
                                    .child("Deep Uninstaller"),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::FONT_BODY))
                                    .text_color(rgb(theme::MUTED))
                                    .child(format!(
                                        "{} installed apps · {shown} shown · Leftover scanner with confidence scoring",
                                        self.apps.len()
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_none()
                            .child(self.app_search(cx))
                            .child(self.batch_button(cx))
                            .child(
                                ui::icon_button("apps-refresh", icons::ROTATE_CW, false).on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.refresh_apps(cx);
                                    }),
                                ),
                            ),
                    ),
            )
            .child(self.app_chip_row(cx))
            .child(list)
            .when(self.app_active.is_some(), |view| {
                view.child(self.active_app_details(cx))
            })
    }

    fn open_quick_look(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry().cloned() else {
            return;
        };
        let body = quick_look_body(&entry);
        self.quick_look = Some(QuickLook { entry, body });
        cx.notify();
    }

    fn quick_look_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(look) = self.quick_look.clone() else {
            return div().id("quick-look-empty");
        };
        let entry = look.entry.clone();
        let body: AnyElement = match &look.body {
            QuickLookBody::Text(text) => div()
                .id("quick-look-text")
                .size_full()
                .overflow_y_scroll()
                .p_4()
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::FONT_META))
                .line_height(relative(1.55))
                .text_color(rgb(theme::TEXT_SOFT))
                .whitespace_normal()
                .child(text.clone())
                .into_any_element(),
            QuickLookBody::Folder => quick_look_note(
                icons::FOLDER_OPEN,
                theme::AMBER,
                "Folder",
                "Open it to browse its contents.",
            ),
            QuickLookBody::Binary => quick_look_note(
                ui::entry_icon(&entry),
                ui::entry_color(&entry),
                "No preview for this file type",
                &format_bytes(entry.size),
            ),
            QuickLookBody::Error(error) => quick_look_note(
                icons::SHIELD_ALERT,
                theme::ROSE,
                "Couldn't read this file",
                error,
            ),
        };
        div()
            .id("quick-look-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme::SCRIM))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.quick_look = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("quick-look-panel")
                    .w(px(680.))
                    .h(px(520.))
                    .max_h(relative(0.82))
                    .rounded(px(theme::RADIUS_XL))
                    .border_1()
                    .border_color(rgba(theme::BORDER_STRONG))
                    .bg(rgb(theme::POPOVER))
                    .shadow_lg()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                    .child(
                        div()
                            .h(px(52.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_3()
                            .px_4()
                            .border_b_1()
                            .border_color(rgba(theme::BORDER_SOFT))
                            .child(ui::entry_badge(&entry, 30.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_size(px(theme::FONT_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::TEXT))
                                            .truncate()
                                            .child(entry.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(theme::FONT_TINY))
                                            .text_color(rgb(theme::FAINT))
                                            .truncate()
                                            .child(format!(
                                                "{} · {}",
                                                ui::type_label(&entry),
                                                format_bytes(entry.size)
                                            )),
                                    ),
                            )
                            .child(
                                ui::icon_button("quick-look-close", icons::X, false).on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.quick_look = None;
                                        cx.notify();
                                    }),
                                ),
                            ),
                    )
                    .child(div().flex_1().min_h_0().flex().child(body))
                    .child(
                        div()
                            .h(px(30.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_4()
                            .border_t_1()
                            .border_color(rgba(theme::BORDER_SOFT))
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::FAINT))
                            .child(ui::kbd("space"))
                            .child("close")
                            .child(div().flex_1())
                            .child("Quick look"),
                    ),
            )
    }

    fn run_context_action(&mut self, action: ContextAction, cx: &mut Context<Self>) {
        self.context_menu = None;
        match action {
            ContextAction::Open => self.open_selected(cx),
            ContextAction::QuickLook => self.open_quick_look(cx),
            ContextAction::Rename => self.begin_rename(cx),
            ContextAction::Copy => self.copy_selection(false, cx),
            ContextAction::Cut => self.copy_selection(true, cx),
            ContextAction::Paste => self.paste(cx),
            ContextAction::Delete => self.delete_selected(cx),
            ContextAction::CopyPath => {
                let path = self
                    .selected_entry()
                    .map(|entry| entry.path.clone())
                    .unwrap_or_else(|| self.current_path());
                self.copy_path(path, cx);
            }
            ContextAction::Reveal => {
                if let Some(entry) = self.selected_entry() {
                    reveal_path(&entry.path);
                }
            }
            ContextAction::NewFolder => self.new_folder(cx),
            ContextAction::Terminal => self.open_terminal(cx),
            ContextAction::Refresh => self.refresh(cx),
        }
        cx.notify();
    }

    fn context_item(
        &mut self,
        label: &'static str,
        icon: &'static [u8],
        action: ContextAction,
        shortcut: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(("ctx", action as usize))
            .h(px(30.))
            .px_2()
            .rounded(px(theme::RADIUS_SM))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_size(px(theme::FONT_UI))
            .text_color(rgb(theme::TEXT_SOFT))
            .hover(|style| style.bg(rgba(theme::HOVER)))
            .active(|style| style.opacity(0.8))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.run_context_action(action, cx);
            }))
            .child(icons::icon(icon, 14., theme::MUTED))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .when_some(shortcut, |item, shortcut| item.child(ui::kbd(shortcut)))
    }

    fn context_menu_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(menu) = self.context_menu.clone() else {
            return div().id("context-empty");
        };
        let mut panel = div()
            .id("context-panel")
            .absolute()
            .left(px(menu.x))
            .top(px(menu.y))
            .w(px(224.))
            .p_1()
            .rounded(px(theme::RADIUS_LG))
            .border_1()
            .border_color(rgba(theme::BORDER_STRONG))
            .bg(rgb(theme::POPOVER))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap_0p5()
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()));

        if menu.has_target {
            panel = panel
                .child(self.context_item(
                    "Open",
                    icons::EXTERNAL_LINK,
                    ContextAction::Open,
                    Some("enter"),
                    cx,
                ))
                .child(self.context_item(
                    "Quick look",
                    icons::EYE,
                    ContextAction::QuickLook,
                    Some("space"),
                    cx,
                ))
                .child(menu_divider())
                .child(self.context_item(
                    "Rename",
                    icons::PENCIL,
                    ContextAction::Rename,
                    Some("F2"),
                    cx,
                ))
                .child(self.context_item(
                    "Copy",
                    icons::COPY,
                    ContextAction::Copy,
                    Some("Ctrl C"),
                    cx,
                ))
                .child(self.context_item(
                    "Cut",
                    icons::SCISSORS,
                    ContextAction::Cut,
                    Some("Ctrl X"),
                    cx,
                ))
                .child(self.context_item(
                    "Move to Recycle Bin",
                    icons::TRASH_2,
                    ContextAction::Delete,
                    Some("Del"),
                    cx,
                ))
                .child(menu_divider())
                .child(self.context_item(
                    "Copy path",
                    icons::COPY,
                    ContextAction::CopyPath,
                    None,
                    cx,
                ))
                .child(self.context_item(
                    "Reveal in Explorer",
                    icons::FOLDER_SEARCH,
                    ContextAction::Reveal,
                    None,
                    cx,
                ));
        } else {
            panel = panel
                .child(self.context_item(
                    "New folder",
                    icons::PLUS,
                    ContextAction::NewFolder,
                    Some("Ctrl Shift N"),
                    cx,
                ))
                .child(self.context_item(
                    "Paste",
                    icons::CORNER_DOWN_LEFT,
                    ContextAction::Paste,
                    Some("Ctrl V"),
                    cx,
                ))
                .child(menu_divider())
                .child(self.context_item(
                    "Open terminal here",
                    icons::TERMINAL,
                    ContextAction::Terminal,
                    Some("Ctrl Shift T"),
                    cx,
                ))
                .child(self.context_item(
                    "Refresh",
                    icons::ROTATE_CW,
                    ContextAction::Refresh,
                    Some("F5"),
                    cx,
                ));
        }

        div()
            .id("context-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.context_menu = None;
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.context_menu = None;
                    cx.notify();
                }),
            )
            .child(panel)
    }

    fn open_disk_usage(&mut self, cx: &mut Context<Self>) {
        let path = self.current_path();
        self.scan_open = true;
        self.scan_running = true;
        self.scan = None;
        self.scan_task = Some(cx.spawn(async move |this, cx| {
            let target = path.clone();
            let result = cx.background_spawn(async move { scan(&target) }).await;
            this.update(cx, |this, cx| {
                this.scan = Some(result);
                this.scan_running = false;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn close_disk_usage(&mut self, cx: &mut Context<Self>) {
        self.scan_open = false;
        self.scan_running = false;
        self.scan_task = None;
        cx.notify();
    }

    fn disk_usage_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let path = self.current_path();
        let body: AnyElement = if self.scan_running {
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .child(icons::icon(icons::HARD_DRIVE, 34., theme::ACCENT_SOFT))
                .child(
                    div()
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::MUTED))
                        .child("Scanning folder…"),
                )
                .child(
                    div()
                        .max_w(px(420.))
                        .truncate()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::FAINT))
                        .child(path.clone()),
                )
                .into_any_element()
        } else if let Some(scan) = self.scan.clone() {
            disk_usage_body(&scan, cx)
        } else {
            div().size_full().into_any_element()
        };

        div()
            .id("disk-usage-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme::SCRIM))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_disk_usage(cx)))
            .child(
                div()
                    .id("disk-usage-panel")
                    .w(px(760.))
                    .h(px(560.))
                    .max_h(relative(0.86))
                    .rounded(px(theme::RADIUS_XL))
                    .border_1()
                    .border_color(rgba(theme::BORDER_STRONG))
                    .bg(rgb(theme::POPOVER))
                    .shadow_lg()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                    .child(
                        div()
                            .h(px(52.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_3()
                            .px_4()
                            .border_b_1()
                            .border_color(rgba(theme::BORDER_SOFT))
                            .child(
                                div()
                                    .size(px(30.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgba(theme::ACCENT_WASH))
                                    .child(icons::icon(
                                        icons::HARD_DRIVE,
                                        16.,
                                        theme::ACCENT_SOFT,
                                    )),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_size(px(theme::FONT_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::TEXT))
                                            .child("Disk usage"),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(theme::FONT_TINY))
                                            .text_color(rgb(theme::FAINT))
                                            .child(path),
                                    ),
                            )
                            .child(
                                ui::pill_button("disk-rescan", "Rescan", icons::ROTATE_CW).on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.open_disk_usage(cx);
                                    }),
                                ),
                            )
                            .child(
                                ui::icon_button("disk-close", icons::X, false).on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.close_disk_usage(cx);
                                    }),
                                ),
                            ),
                    )
                    .child(div().flex_1().min_h_0().flex().child(body))
                    .child(
                        div()
                            .h(px(30.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_4()
                            .border_t_1()
                            .border_color(rgba(theme::BORDER_SOFT))
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::FAINT))
                            .child(ui::kbd("esc"))
                            .child("close")
                            .child(div().flex_1())
                            .child("Recursive scan · local disk"),
                    ),
            )
    }

    fn folder_heading(&self) -> Div {
        let title = self.tab().title.clone();
        let (count, size) = self
            .tab()
            .listing
            .as_ref()
            .map(|listing| {
                let size: u64 = listing
                    .entries
                    .iter()
                    .filter(|entry| entry.kind == EntryKind::File)
                    .map(|entry| entry.size)
                    .sum();
                (listing.entries.len(), size)
            })
            .unwrap_or((0, 0));
        div()
            .flex_none()
            .flex()
            .items_end()
            .gap_3()
            .px_3()
            .pt_3()
            .pb_1()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_family(theme::DISPLAY_FONT)
                            .text_size(px(theme::FONT_DISPLAY))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT))
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .font_features(ui::tnum())
                            .text_size(px(theme::FONT_META))
                            .text_color(rgb(theme::MUTED))
                            .child(format!("{count} items · {}", format_bytes(size))),
                    ),
            )
    }

    fn filter_chips(&mut self, cx: &mut Context<Self>) -> Div {
        let mut row = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .pt_2()
            .pb_1();
        for (index, chip) in [
            QuickFilter::All,
            QuickFilter::Folders,
            QuickFilter::Files,
            QuickFilter::Archives,
            QuickFilter::Media,
        ]
        .into_iter()
        .enumerate()
        {
            let active = self.quick_filter == chip;
            row = row.child(
                div()
                    .id(("filter-chip", index))
                    .h(px(26.))
                    .px_2()
                    .rounded_full()
                    .border_1()
                    .border_color(if active {
                        rgba(theme::accent_alpha(0x40))
                    } else {
                        rgba(theme::BORDER)
                    })
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(theme::FONT_TINY))
                    .text_color(if active {
                        rgb(theme::ACCENT_SOFT)
                    } else {
                        rgb(theme::MUTED)
                    })
                    .when(active, |chip| chip.bg(rgba(theme::ACCENT_WASH)))
                    .when(!active, |chip| {
                        chip.hover(|style| style.bg(rgba(theme::HOVER)))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.quick_filter = chip;
                        this.refresh_visible();
                        cx.notify();
                    }))
                    .child(chip.label()),
            );
        }
        row
    }

    fn name_edit_row(&mut self) -> Div {
        let draft = self
            .name_edit
            .as_ref()
            .map(|edit| edit.draft.clone())
            .unwrap_or_default();
        div()
            .mx_2()
            .mb_1()
            .h(px(theme::ROW_H))
            .px_2()
            .rounded(px(theme::RADIUS_SM))
            .border_1()
            .border_color(rgba(theme::accent_alpha(0x66)))
            .bg(rgba(theme::accent_alpha(0x10)))
            .flex()
            .items_center()
            .gap_2()
            .child(icons::icon(icons::PENCIL, 14., theme::ACCENT_SOFT))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(theme::FONT_BODY))
                    .text_color(rgb(theme::TEXT))
                    .child(draft),
            )
            .child(div().w(px(1.)).h(px(14.)).bg(rgb(theme::ACCENT_SOFT)))
            .child(div().flex_1())
            .child(ui::kbd("esc"))
            .child(ui::kbd("enter"))
    }

    fn palette_items(&self) -> Vec<PaletteItem> {
        let mut items = Vec::new();
        for location in &self.locations {
            items.push(PaletteItem {
                label: location.label.clone(),
                hint: location.path.clone(),
                icon: ui::location_icon(&location.id),
                command: PaletteCommand::Navigate(location.path.clone()),
            });
        }
        for drive in &self.drives {
            let label = match &drive.label {
                Some(label) => format!("{} · {}", drive.name, label),
                None => drive.name.clone(),
            };
            items.push(PaletteItem {
                label,
                hint: drive.mount_point.clone(),
                icon: icons::HARD_DRIVE,
                command: PaletteCommand::Navigate(drive.mount_point.clone()),
            });
        }
        items.push(PaletteItem {
            label: "New tab".into(),
            hint: "Ctrl T".into(),
            icon: icons::PLUS,
            command: PaletteCommand::NewTab,
        });
        items.push(PaletteItem {
            label: "Close tab".into(),
            hint: "Ctrl W".into(),
            icon: icons::X,
            command: PaletteCommand::CloseTab,
        });
        items.push(PaletteItem {
            label: "Refresh folder".into(),
            hint: "F5".into(),
            icon: icons::ROTATE_CW,
            command: PaletteCommand::Refresh,
        });
        items.push(PaletteItem {
            label: "Rename selected".into(),
            hint: "F2".into(),
            icon: icons::PENCIL,
            command: PaletteCommand::Rename,
        });
        items.push(PaletteItem {
            label: "New folder".into(),
            hint: "Ctrl Shift N".into(),
            icon: icons::PLUS,
            command: PaletteCommand::NewFolder,
        });
        items.push(PaletteItem {
            label: "Move to Recycle Bin".into(),
            hint: "Del".into(),
            icon: icons::TRASH_2,
            command: PaletteCommand::Delete,
        });
        items.push(PaletteItem {
            label: "Copy selected".into(),
            hint: "Ctrl C".into(),
            icon: icons::COPY,
            command: PaletteCommand::Copy,
        });
        items.push(PaletteItem {
            label: "Cut selected".into(),
            hint: "Ctrl X".into(),
            icon: icons::SCISSORS,
            command: PaletteCommand::Cut,
        });
        items.push(PaletteItem {
            label: "Paste here".into(),
            hint: "Ctrl V".into(),
            icon: icons::CORNER_DOWN_LEFT,
            command: PaletteCommand::Paste,
        });
        items.push(PaletteItem {
            label: "Quick look".into(),
            hint: "Space".into(),
            icon: icons::EYE,
            command: PaletteCommand::QuickLook,
        });
        items.push(PaletteItem {
            label: "Open terminal here".into(),
            hint: "Ctrl Shift T".into(),
            icon: icons::TERMINAL,
            command: PaletteCommand::Terminal,
        });
        items.push(PaletteItem {
            label: "Analyze disk usage".into(),
            hint: "Ctrl Shift D".into(),
            icon: icons::HARD_DRIVE,
            command: PaletteCommand::DiskUsage,
        });
        items.push(PaletteItem {
            label: "Open uninstaller".into(),
            hint: "Ctrl Shift U".into(),
            icon: icons::PACKAGE,
            command: PaletteCommand::Uninstaller,
        });
        items.push(PaletteItem {
            label: if self.show_hidden {
                "Hide hidden files".into()
            } else {
                "Show hidden files".into()
            },
            hint: String::new(),
            icon: if self.show_hidden {
                icons::EYE
            } else {
                icons::EYE_OFF
            },
            command: PaletteCommand::ToggleHidden,
        });
        items.push(PaletteItem {
            label: if self.view == ViewMode::List {
                "Switch to grid view".into()
            } else {
                "Switch to list view".into()
            },
            hint: String::new(),
            icon: if self.view == ViewMode::List {
                icons::LAYOUT_GRID
            } else {
                icons::LIST
            },
            command: PaletteCommand::ToggleView,
        });
        items.push(PaletteItem {
            label: if self.details_open {
                "Hide details panel".into()
            } else {
                "Show details panel".into()
            },
            hint: String::new(),
            icon: icons::PANEL_RIGHT,
            command: PaletteCommand::ToggleDetails,
        });
        items.push(PaletteItem {
            label: "Edit path".into(),
            hint: "Ctrl L".into(),
            icon: icons::PENCIL,
            command: PaletteCommand::EditPath,
        });
        items.push(PaletteItem {
            label: "Copy current path".into(),
            hint: self.current_path(),
            icon: icons::COPY,
            command: PaletteCommand::CopyPath,
        });
        items
    }

    fn filtered_palette(&self) -> Vec<PaletteItem> {
        let query = self.palette_query.trim().to_lowercase();
        self.palette_items()
            .into_iter()
            .filter(|item| {
                query.is_empty()
                    || format!("{} {}", item.label, item.hint)
                        .to_lowercase()
                        .contains(&query)
            })
            .collect()
    }

    fn run_palette(&mut self, cx: &mut Context<Self>) {
        let items = self.filtered_palette();
        if let Some(item) = items.get(self.palette_active).cloned() {
            match item.command {
                PaletteCommand::Navigate(path) => self.navigate(path, cx),
                PaletteCommand::NewTab => self.new_tab(cx),
                PaletteCommand::CloseTab => self.close_tab(self.active, cx),
                PaletteCommand::Refresh => self.refresh(cx),
                PaletteCommand::ToggleHidden => {
                    self.show_hidden = !self.show_hidden;
                    self.refresh_visible();
                }
                PaletteCommand::ToggleView => {
                    self.view = match self.view {
                        ViewMode::List => ViewMode::Grid,
                        ViewMode::Grid => ViewMode::List,
                    };
                }
                PaletteCommand::ToggleDetails => self.details_open = !self.details_open,
                PaletteCommand::EditPath => self.begin_path_edit(cx),
                PaletteCommand::Rename => self.begin_rename(cx),
                PaletteCommand::NewFolder => self.new_folder(cx),
                PaletteCommand::Delete => self.delete_selected(cx),
                PaletteCommand::Copy => self.copy_selection(false, cx),
                PaletteCommand::Cut => self.copy_selection(true, cx),
                PaletteCommand::Paste => self.paste(cx),
                PaletteCommand::QuickLook => self.open_quick_look(cx),
                PaletteCommand::Terminal => self.open_terminal(cx),
                PaletteCommand::DiskUsage => self.open_disk_usage(cx),
                PaletteCommand::Uninstaller => self.set_page(AppPage::Uninstaller, cx),
                PaletteCommand::CopyPath => {
                    let path = self.current_path();
                    self.copy_path(path, cx);
                }
            }
        }
        self.palette_open = false;
        self.palette_query.clear();
        self.palette_active = 0;
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let key = keystroke.key.as_str();
        let modifiers = keystroke.modifiers;
        let mod_key = modifiers.control || modifiers.platform;
        let typed = keystroke.key_char.clone();

        if self.scan_open {
            if key == "escape" {
                self.close_disk_usage(cx);
            }
            return;
        }

        if self.quick_look.is_some() {
            if key == "escape" || key == "space" {
                self.quick_look = None;
                cx.notify();
            }
            return;
        }

        if self.context_menu.is_some() {
            if key == "escape" {
                self.context_menu = None;
                cx.notify();
            }
            return;
        }

        if self.palette_open {
            match key {
                "escape" => {
                    self.palette_open = false;
                    self.palette_query.clear();
                }
                "up" => self.palette_active = self.palette_active.saturating_sub(1),
                "down" => {
                    let count = self.filtered_palette().len();
                    self.palette_active = (self.palette_active + 1).min(count.saturating_sub(1));
                }
                "enter" => {
                    self.run_palette(cx);
                    return;
                }
                "backspace" => {
                    self.palette_query.pop();
                    self.palette_active = 0;
                }
                _ => {
                    if !mod_key {
                        if let Some(ch) = typed {
                            self.palette_query.push_str(&ch);
                            self.palette_active = 0;
                        }
                    }
                }
            }
            cx.notify();
            return;
        }

        if self.sort_menu_open {
            if key == "escape" {
                self.sort_menu_open = false;
                cx.notify();
            }
            return;
        }

        if self.name_edit.is_some() {
            match key {
                "escape" => self.name_edit = None,
                "enter" => {
                    self.commit_name_edit(cx);
                    return;
                }
                "backspace" => {
                    if let Some(edit) = &mut self.name_edit {
                        edit.draft.pop();
                    }
                }
                _ => {
                    if !mod_key {
                        if let Some(ch) = typed {
                            if let Some(edit) = &mut self.name_edit {
                                edit.draft.push_str(&ch);
                            }
                        }
                    }
                }
            }
            cx.notify();
            return;
        }

        if self.apps_filter_editing {
            match key {
                "escape" => {
                    if self.apps_filter.is_empty() {
                        self.apps_filter_editing = false;
                    } else {
                        self.apps_filter.clear();
                    }
                }
                "enter" => self.apps_filter_editing = false,
                "backspace" => {
                    self.apps_filter.pop();
                }
                _ => {
                    if !mod_key {
                        if let Some(ch) = typed {
                            self.apps_filter.push_str(&ch);
                        }
                    }
                }
            }
            cx.notify();
            return;
        }

        if self.path_editing {
            match key {
                "escape" => self.path_editing = false,
                "enter" => {
                    self.commit_path(cx);
                    return;
                }
                "backspace" => {
                    self.path_draft.pop();
                }
                _ => {
                    if !mod_key {
                        if let Some(ch) = typed {
                            self.path_draft.push_str(&ch);
                        }
                    }
                }
            }
            cx.notify();
            return;
        }

        if self.filter_editing {
            match key {
                "escape" => {
                    if self.filter.is_empty() {
                        self.filter_editing = false;
                    } else {
                        self.filter.clear();
                        self.refresh_visible();
                    }
                }
                "enter" => self.filter_editing = false,
                "backspace" => {
                    self.filter.pop();
                    self.refresh_visible();
                }
                _ => {
                    if !mod_key {
                        if let Some(ch) = typed {
                            self.filter.push_str(&ch);
                            self.refresh_visible();
                        }
                    }
                }
            }
            cx.notify();
            return;
        }

        if mod_key {
            match key {
                "n" if modifiers.shift => self.new_folder(cx),
                "t" if modifiers.shift => self.open_terminal(cx),
                "d" if modifiers.shift => self.open_disk_usage(cx),
                "u" if modifiers.shift => self.set_page(AppPage::Uninstaller, cx),
                "c" => self.copy_selection(false, cx),
                "x" => self.copy_selection(true, cx),
                "v" => self.paste(cx),
                "k" => {
                    self.palette_open = true;
                    self.palette_query.clear();
                    self.palette_active = 0;
                }
                "t" => self.new_tab(cx),
                "tab" => self.cycle_tab(if modifiers.shift { -1 } else { 1 }, cx),
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" => {
                    if let Ok(number) = key.parse::<usize>() {
                        let index = if number == 9 {
                            self.tabs.len().saturating_sub(1)
                        } else {
                            number - 1
                        };
                        self.activate_tab(index, cx);
                    }
                }
                "w" => self.close_tab(self.active, cx),
                "l" => self.begin_path_edit(cx),
                "f" => {
                    self.filter_editing = true;
                    cx.notify();
                }
                _ => {}
            }
            return;
        }

        if self.page == AppPage::Uninstaller {
            match key {
                "up" => self.move_app_selection(-1, cx),
                "down" => self.move_app_selection(1, cx),
                "escape" => {
                    self.apps_filter.clear();
                    self.apps_filter_editing = false;
                    self.apps_chip = AppChip::All;
                    cx.notify();
                }
                _ => {}
            }
            return;
        }

        match key {
            "up" if modifiers.alt => self.up(cx),
            "left" if modifiers.alt => self.back(cx),
            "right" if modifiers.alt => self.forward(cx),
            "up" => self.move_selection(-1, cx),
            "down" => self.move_selection(1, cx),
            "pageup" => self.move_selection(-10, cx),
            "pagedown" => self.move_selection(10, cx),
            "home" => self.select_edge(true, cx),
            "end" => self.select_edge(false, cx),
            "backspace" => self.up(cx),
            "space" => self.open_quick_look(cx),
            "enter" => self.open_selected(cx),
            "escape" => {
                self.clear_selection();
                cx.notify();
            }
            "f2" => self.begin_rename(cx),
            "f5" => self.refresh(cx),
            "delete" => self.delete_selected(cx),
            _ => {
                if !mod_key {
                    if let Some(ch) = typed {
                        if ch
                            .chars()
                            .next()
                            .map(|c| c.is_alphanumeric())
                            .unwrap_or(false)
                        {
                            self.jump_to_letter(&ch, cx);
                        }
                    }
                }
            }
        }
    }

    fn tab_strip(&mut self, cx: &mut Context<Self>) -> Div {
        let active = self.active;
        let count = self.tabs.len();
        let mut row = div()
            .h(px(theme::TAB_STRIP_H))
            .flex_none()
            .flex()
            .items_center()
            .bg(rgb(theme::WINDOW))
            .gap_3()
            .px_3()
            .border_b_1()
            .border_color(rgba(theme::BORDER_SOFT))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_none()
                    .child(
                        div()
                            .size(px(34.))
                            .rounded_full()
                            .bg(rgb(theme::ACCENT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icons::icon(icons::FOLDER, 18., theme::ON_ACCENT)),
                    )
                    .child(
                        div()
                            .font_family(theme::DISPLAY_FONT)
                            .text_size(px(theme::FONT_HEADLINE))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT))
                            .child("Kestrel"),
                    ),
            );

        let mut tabs = div()
            .flex()
            .items_center()
            .gap_1()
            .p(px(3.))
            .rounded_full()
            .bg(rgba(theme::HOVER));

        for index in 0..count {
            let is_active = index == active;
            let title = self.tabs[index].title.clone();
            let group: SharedString = format!("tab-{index}").into();
            let mut tab = div()
                .id(("tab", index))
                .group(group.clone())
                .h(px(theme::TAB_H))
                .px_3()
                .rounded_full()
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(theme::FONT_UI))
                .text_color(if is_active {
                    rgb(theme::TEXT)
                } else {
                    rgb(theme::MUTED)
                })
                .when(is_active, |tab| {
                    tab.bg(rgb(theme::RAISED))
                        .border_1()
                        .border_color(rgba(theme::BORDER_STRONG))
                })
                .when(!is_active, |tab| {
                    tab.hover(|style| {
                        style
                            .bg(rgba(theme::HOVER))
                            .text_color(rgb(theme::TEXT_SOFT))
                    })
                })
                .active(|style| style.opacity(0.85))
                .transitions(|transitions| {
                    transitions
                        .bg(millis(theme::MOTION_FAST))
                        .text_color(millis(theme::MOTION_FAST))
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.activate_tab(index, cx);
                }))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        this.close_tab(index, cx);
                    }),
                )
                .child(icons::icon(
                    icons::FOLDER,
                    14.,
                    if is_active {
                        theme::ACCENT
                    } else {
                        theme::FAINT
                    },
                ))
                .child(div().max_w(px(160.)).truncate().child(title));

            if count > 1 {
                tab = tab.child(
                    div()
                        .id(("tab-close", index))
                        .size(px(18.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .opacity(if is_active { 1. } else { 0. })
                        .group_hover(group, |style| style.opacity(1.))
                        .hover(|style| style.bg(rgba(theme::HOVER_STRONG)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.close_tab(index, cx);
                        }))
                        .child(icons::icon(icons::X, 11., theme::MUTED)),
                );
            }
            tabs = tabs.child(tab);
        }

        tabs = tabs.child(
            div()
                .id("new-tab")
                .size(px(28.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|style| style.bg(rgba(theme::HOVER_STRONG)))
                .active(|style| style.opacity(0.7))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.new_tab(cx)))
                .child(icons::icon(icons::PLUS, 14., theme::MUTED)),
        );
        row = row
            .child(tabs)
            .child(div().flex_1())
            .child(
                div()
                    .id("palette-open")
                    .h(px(30.))
                    .px_3()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .gap_1()
                    .border_1()
                    .border_color(rgba(theme::BORDER))
                    .bg(rgb(theme::RAISED))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::RAISED_HOVER)))
                    .active(|style| style.opacity(0.8))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.palette_open = true;
                        this.palette_query.clear();
                        this.palette_active = 0;
                        cx.notify();
                    }))
                    .child(icons::icon(icons::COMMAND, 13., theme::ACCENT))
                    .child(
                        div()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::TEXT_SOFT))
                            .child("Command"),
                    )
                    .child(ui::kbd("Ctrl K")),
            );
        row
    }

    fn address_bar(&mut self, cx: &mut Context<Self>) -> Div {
        let path = self.current_path();
        let can_back = self.tab().index > 0;
        let can_forward = self.tab().index + 1 < self.tab().history.len();
        let can_up = self
            .tab()
            .listing
            .as_ref()
            .and_then(|listing| listing.parent.as_ref())
            .is_some();
        let match_count = self.visible.len();

        let mut bar = div()
            .h(px(theme::ADDRESS_BAR_H))
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .px_3()
            .child(
                ui::nav_button("nav-back", icons::ARROW_LEFT, can_back)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.back(cx))),
            )
            .child(
                ui::nav_button("nav-forward", icons::ARROW_RIGHT, can_forward)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.forward(cx))),
            )
            .child(
                ui::nav_button("nav-up", icons::ARROW_UP, can_up)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.up(cx))),
            );

        if self.path_editing {
            bar = bar.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(theme::ADDRESS_FIELD_H))
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_3()
                    .rounded_full()
                    .border_1()
                    .border_color(rgba(theme::accent_alpha(0x66)))
                    .bg(rgba(theme::accent_alpha(0x12)))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::TEXT))
                            .child(self.path_draft.clone()),
                    )
                    .child(div().w(px(1.)).h(px(14.)).bg(rgb(theme::ACCENT_SOFT)))
                    .child(div().flex_1())
                    .child(ui::kbd("esc"))
                    .child(ui::kbd("enter")),
            );
        } else {
            let home = self
                .locations
                .iter()
                .find(|location| location.id == "home")
                .map(|location| location.path.clone());
            let at_home = home.map(|home| same_path(&path, &home)).unwrap_or(false);
            let segments = split_path(&path);
            let mut crumbs = div()
                .flex_1()
                .min_w_0()
                .h(px(theme::ADDRESS_FIELD_H))
                .flex()
                .items_center()
                .gap_0p5()
                .px_1();

            for (position, (label, full)) in segments.iter().enumerate() {
                let last = position + 1 == segments.len();
                if position > 0 {
                    crumbs = crumbs.child(icons::icon(icons::CHEVRON_RIGHT, 11., theme::FAINT));
                }
                let leading_icon = if position == 0 {
                    Some(if at_home {
                        icons::HOUSE
                    } else {
                        icons::HARD_DRIVE
                    })
                } else {
                    None
                };
                crumbs = crumbs.child(
                    div()
                        .id(("crumb", position))
                        .h(px(28.))
                        .px_2()
                        .rounded_full()
                        .flex()
                        .items_center()
                        .gap_1()
                        .cursor_pointer()
                        .text_size(px(theme::FONT_UI))
                        .text_color(if last {
                            rgb(theme::ACCENT_SOFT)
                        } else {
                            rgb(theme::MUTED)
                        })
                        .when(last, |crumb| {
                            crumb
                                .bg(rgba(theme::ACCENT_WASH))
                                .font_weight(FontWeight::MEDIUM)
                        })
                        .when(!last, |crumb| {
                            crumb.hover(|style| {
                                style
                                    .bg(rgba(theme::HOVER))
                                    .text_color(rgb(theme::TEXT_SOFT))
                            })
                        })
                        .on_click(cx.listener({
                            let target = full.clone();
                            move |this, _: &ClickEvent, _, cx| {
                                this.navigate(target.clone(), cx);
                            }
                        }))
                        .when_some(leading_icon, |crumb, icon| {
                            crumb.child(icons::icon(
                                icon,
                                13.,
                                if last {
                                    theme::ACCENT_SOFT
                                } else {
                                    theme::MUTED
                                },
                            ))
                        })
                        .child(div().max_w(px(200.)).truncate().child(label.clone())),
                );
            }

            crumbs = crumbs.child(
                div()
                    .id("crumb-edit")
                    .flex_1()
                    .h_full()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.begin_path_edit(cx))),
            );

            bar = bar.child(crumbs);
        }

        let search_color = if self.filter.is_empty() {
            rgb(theme::FAINT)
        } else {
            rgb(theme::TEXT)
        };
        let search_text = if self.filter.is_empty() {
            format!("Search in {}", self.tab().title)
        } else {
            self.filter.clone()
        };
        let filter_editing = self.filter_editing;
        let filter_empty = self.filter.is_empty();
        bar = bar.child(
            div()
                .id("search-box")
                .w(px(280.))
                .h(px(theme::ADDRESS_FIELD_H))
                .flex_none()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .rounded_full()
                .border_1()
                .border_color(rgba(if filter_editing {
                    theme::accent_alpha(0x66)
                } else {
                    theme::BORDER
                }))
                .bg(if filter_editing {
                    rgba(theme::accent_alpha(0x10))
                } else {
                    rgb(theme::RAISED)
                })
                .hover(|style| style.bg(rgb(theme::RAISED_HOVER)))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.filter_editing = true;
                    cx.notify();
                }))
                .child(icons::icon(
                    icons::SEARCH,
                    14.,
                    if filter_editing {
                        theme::ACCENT_SOFT
                    } else {
                        theme::FAINT
                    },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(theme::FONT_UI))
                        .text_color(search_color)
                        .child(search_text),
                )
                .when(filter_editing, |input| {
                    input.child(div().w(px(1.)).h(px(12.)).bg(rgb(theme::ACCENT_SOFT)))
                })
                .when(!filter_empty, |input| {
                    input
                        .child(
                            div()
                                .flex_none()
                                .font_features(ui::tnum())
                                .text_size(px(theme::FONT_TINY))
                                .text_color(rgb(theme::FAINT))
                                .child(match_count.to_string()),
                        )
                        .child(
                            div()
                                .id("clear-filter")
                                .size(px(18.))
                                .rounded(px(theme::RADIUS_XS))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|style| style.bg(rgba(theme::HOVER_STRONG)))
                                .active(|style| style.opacity(0.7))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.filter.clear();
                                    this.refresh_visible();
                                    cx.notify();
                                }))
                                .child(icons::icon(icons::X, 12., theme::MUTED)),
                        )
                }),
        );
        bar
    }

    fn command_bar(&mut self, cx: &mut Context<Self>) -> Div {
        let sort_icon = if self.sort_dir > 0 {
            icons::CHEVRON_DOWN
        } else {
            icons::CHEVRON_RIGHT
        };
        div()
            .h(px(theme::COMMAND_BAR_H))
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .px_3()
            .pb_1()
            .child(
                div()
                    .id("sort-pill")
                    .h(px(30.))
                    .px_3()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgba(theme::HOVER_STRONG)))
                    .active(|style| style.opacity(0.8))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.sort_menu_open = !this.sort_menu_open;
                        cx.notify();
                    }))
                    .child(icons::icon(icons::ARROW_UP_DOWN, 14., theme::MUTED))
                    .child(
                        div()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::TEXT_SOFT))
                            .child(self.sort_label()),
                    )
                    .child(icons::icon(sort_icon, 12., theme::FAINT)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .p(px(2.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgba(theme::BORDER))
                    .bg(rgb(theme::RAISED))
                    .child(
                        ui::icon_button("view-list", icons::LIST, self.view == ViewMode::List)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.view = ViewMode::List;
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::icon_button(
                            "view-grid",
                            icons::LAYOUT_GRID,
                            self.view == ViewMode::Grid,
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.view = ViewMode::Grid;
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(ui::divider())
            .child(
                ui::icon_button("toggle-hidden", icons::EYE, self.show_hidden).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.show_hidden = !this.show_hidden;
                        this.refresh_visible();
                        cx.notify();
                    }),
                ),
            )
            .child(
                ui::icon_button("refresh", icons::ROTATE_CW, false)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx))),
            )
            .child(div().flex_1())
            .child(
                ui::icon_button("details-toggle", icons::PANEL_RIGHT, self.details_open).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.details_open = !this.details_open;
                        cx.notify();
                    }),
                ),
            )
    }

    fn sidebar_nav(&mut self, cx: &mut Context<Self>) -> Div {
        let uninstaller_active = self.page == AppPage::Uninstaller;
        let explorer_active = self.page == AppPage::Explorer;
        let app_count = self.apps.len();
        div()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(self.nav_pill(
                0,
                "Explorer",
                icons::FOLDER,
                explorer_active,
                None,
                NavAction::Explorer,
                cx,
            ))
            .child(self.nav_pill(
                1,
                "Disk Analyzer",
                icons::HARD_DRIVE,
                false,
                Some("$MFT".to_string()),
                NavAction::Disk,
                cx,
            ))
            .child(self.nav_pill(
                2,
                "Media Engine",
                icons::VIDEO,
                false,
                None,
                NavAction::Media,
                cx,
            ))
            .child(self.nav_pill(
                3,
                "Uninstaller",
                icons::PACKAGE,
                uninstaller_active,
                Some(app_count.to_string()).filter(|count| count != "0"),
                NavAction::Uninstaller,
                cx,
            ))
    }

    fn nav_pill(
        &mut self,
        index: usize,
        label: &'static str,
        icon: &'static [u8],
        active: bool,
        badge: Option<String>,
        action: NavAction,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(("nav-pill", index))
            .h(px(34.))
            .w_full()
            .px_3()
            .rounded_full()
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_size(px(theme::FONT_UI))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if active {
                rgb(theme::ACCENT_SOFT)
            } else {
                rgb(theme::MUTED)
            })
            .when(active, |pill| pill.bg(rgba(theme::ACCENT_WASH)))
            .when(!active, |pill| {
                pill.hover(|style| style.bg(rgba(theme::HOVER)))
            })
            .active(|style| style.opacity(0.85))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| match action {
                NavAction::Explorer => this.set_page(AppPage::Explorer, cx),
                NavAction::Disk => this.open_disk_usage(cx),
                NavAction::Media => this.open_quick_look(cx),
                NavAction::Uninstaller => this.set_page(AppPage::Uninstaller, cx),
            }))
            .child(icons::icon(
                icon,
                16.,
                if active { theme::ACCENT } else { theme::SLATE },
            ))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .when_some(badge, |pill, badge| {
                pill.child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::FAINT))
                        .child(badge),
                )
            })
    }

    fn sidebar(&mut self, cx: &mut Context<Self>) -> Div {
        let current = self.current_path();
        let column = div()
            .w(px(theme::SIDEBAR_W))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .rounded(px(theme::RADIUS_XL))
            .bg(rgb(theme::PANEL))
            .py_1();

        let mut scroll = div()
            .id("sidebar-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_2()
            .pb_2();

        if self.page == AppPage::Explorer {
            scroll = scroll.child(
                div().pt_2().child(
                    div()
                        .id("sidebar-new-folder")
                        .h(px(34.))
                        .w_full()
                        .rounded_full()
                        .bg(rgb(theme::ACCENT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .cursor_pointer()
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::ON_ACCENT))
                        .hover(|style| style.opacity(0.9))
                        .active(|style| style.opacity(0.8))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.new_folder(cx)))
                        .child(icons::icon(icons::PLUS, 14., theme::ON_ACCENT))
                        .child("New folder"),
                ),
            );
        }
        scroll = scroll.child(div().pt_3().child(self.sidebar_nav(cx)));
        scroll = scroll.child(ui::section_label("QUICK ACCESS"));
        for (index, location) in self.locations.clone().into_iter().enumerate() {
            let path = location.path.clone();
            let active = same_path(&current, &path);
            let icon = ui::location_icon(&location.id);
            scroll = scroll.child(
                sidebar_item(("loc", index), &location.label, icon, active).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.navigate(path.clone(), cx);
                    },
                )),
            );
        }

        let mut drives_panel = div()
            .flex_none()
            .px_2()
            .pb_2()
            .flex()
            .flex_col()
            .child(ui::section_label("DRIVES"));
        for (index, drive) in self.drives.clone().into_iter().enumerate() {
            let mount = drive.mount_point.clone();
            let active = same_path(&current, &mount);
            let used = drive.total_bytes.saturating_sub(drive.free_bytes);
            let percent = if drive.total_bytes > 0 {
                used as f32 / drive.total_bytes as f32
            } else {
                0.
            };
            let bar_color = if percent > 0.9 {
                theme::ROSE
            } else if percent > 0.7 {
                theme::AMBER
            } else {
                theme::ACCENT
            };
            let label = drive.label.clone().unwrap_or_else(|| drive.name.clone());
            let free = format_bytes(drive.free_bytes);
            let total = format_bytes(drive.total_bytes);
            let drive_icon = match drive.kind {
                DriveKind::Optical => icons::DISC_3,
                DriveKind::Network => icons::EXTERNAL_LINK,
                _ => icons::HARD_DRIVE,
            };

            drives_panel = drives_panel.child(
                div()
                    .id(("drive", index))
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded(px(theme::RADIUS_LG))
                    .border_1()
                    .border_color(if active {
                        rgba(theme::accent_alpha(0x33))
                    } else {
                        rgba(0x00000000)
                    })
                    .flex()
                    .gap_2()
                    .cursor_pointer()
                    .when(active, |item| item.bg(rgba(theme::ACCENT_WASH)))
                    .when(!active, |item| {
                        item.hover(|style| style.bg(rgba(theme::HOVER)))
                    })
                    .active(|style| style.opacity(0.9))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.navigate(mount.clone(), cx);
                    }))
                    .child(icons::icon(
                        drive_icon,
                        16.,
                        if active {
                            theme::ACCENT_SOFT
                        } else {
                            theme::SLATE
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(theme::FONT_UI))
                                            .text_color(rgb(theme::TEXT_SOFT))
                                            .child(label),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .px_1()
                                            .rounded(px(theme::RADIUS_XS))
                                            .bg(rgba(theme::BORDER_SOFT))
                                            .text_size(px(theme::FONT_TINY))
                                            .text_color(rgb(theme::FAINT))
                                            .child(drive.name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .h(px(4.))
                                    .w_full()
                                    .rounded_full()
                                    .bg(rgba(theme::TRACK))
                                    .child(
                                        div()
                                            .h_full()
                                            .rounded_full()
                                            .bg(rgb(bar_color))
                                            .w(relative(percent)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::FONT_TINY))
                                    .text_color(rgb(theme::FAINT))
                                    .child(format!("{free} free of {total}")),
                            ),
                    ),
            );
        }

        column.child(scroll).child(drives_panel)
    }

    fn file_header(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .h(px(theme::HEADER_H))
            .flex_none()
            .flex()
            .items_center()
            .gap_2p5()
            .px_4()
            .border_b_1()
            .border_color(rgba(theme::BORDER_SOFT))
            .text_size(px(theme::FONT_LABEL))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme::FAINT))
            .child(div().w(px(26.)).flex_none())
            .child(self.sort_header("NAME", SortKey::Name, None, true, cx))
            .child(self.sort_header("MODIFIED", SortKey::Modified, Some(COL_MODIFIED), false, cx))
            .child(self.sort_header("TYPE", SortKey::Type, Some(COL_TYPE), false, cx))
            .child(self.sort_header("SIZE", SortKey::Size, Some(COL_SIZE), false, cx))
    }

    fn sort_header(
        &mut self,
        label: &'static str,
        key: SortKey,
        width: Option<f32>,
        grow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.sort_key == key;
        let arrow = if active {
            if self.sort_dir > 0 {
                icons::CHEVRON_UP
            } else {
                icons::CHEVRON_DOWN
            }
        } else {
            icons::CHEVRON_DOWN
        };
        div()
            .id(label)
            .h_full()
            .flex()
            .items_center()
            .gap_1()
            .when(grow, |header| header.flex_1())
            .when_some(width, |header, width| header.w(px(width)).flex_none())
            .when(key == SortKey::Size, |header| header.justify_end())
            .hover(|style| style.text_color(rgb(theme::MUTED)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.toggle_sort(key);
                cx.notify();
            }))
            .child(label)
            .child(icons::icon(
                arrow,
                10.,
                if active {
                    theme::TEXT_SOFT
                } else {
                    theme::FAINT
                },
            ))
    }

    fn file_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let mut pane = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.context_menu = Some(ContextMenuState {
                        x: f32::from(event.position.x),
                        y: f32::from(event.position.y),
                        has_target: false,
                    });
                    cx.notify();
                }),
            );

        if let Some(error) = self.tab().error.clone() {
            return pane.child(empty_state(
                icons::SHIELD_ALERT,
                "Couldn't open this folder",
                &error,
            ));
        }

        if self.name_edit.is_some() {
            pane = pane.child(self.name_edit_row());
        }
        pane = pane.child(self.folder_heading());
        pane = pane.child(self.filter_chips(cx));

        match self.view {
            ViewMode::List => {
                pane = pane.child(self.file_header(cx));
                let entries = self.visible.clone();
                if entries.is_empty() {
                    let title = if self.filter.is_empty() {
                        "This folder is empty"
                    } else {
                        "No matches"
                    };
                    let hint = if self.filter.is_empty() {
                        "Drop something in here and it will show up."
                    } else {
                        "Try a different name, or clear the search."
                    };
                    let action = self.empty_action(cx);
                    return pane.child(empty_state_with(icons::FOLDER_OPEN, title, hint, action));
                }
                let selection = self.selection.clone();
                let weak = cx.weak_entity();
                let rows = uniform_list("file-rows", entries.len(), move |range, _window, _cx| {
                    range
                        .map(|index| {
                            let entry = entries[index].clone();
                            let is_selected = selection.iter().any(|path| path == &entry.path);
                            let weak = weak.clone();
                            let menu_weak = weak.clone();
                            let clicked_path = entry.path.clone();
                            let opened = entry.clone();
                            file_row(&entry, index, is_selected)
                                .on_click(move |event: &ClickEvent, _window, cx| {
                                    weak.update(cx, |this, cx| {
                                        this.select_click(
                                            index,
                                            clicked_path.clone(),
                                            event.modifiers(),
                                        );
                                        if event.click_count() == 2 {
                                            this.open_entry(opened.clone(), cx);
                                        }
                                        cx.notify();
                                    })
                                    .ok();
                                })
                                .on_mouse_down(
                                    MouseButton::Right,
                                    move |event: &MouseDownEvent, _window, cx| {
                                        let x = f32::from(event.position.x);
                                        let y = f32::from(event.position.y);
                                        menu_weak
                                            .update(cx, |this, cx| {
                                                this.select_only(index);
                                                this.context_menu = Some(ContextMenuState {
                                                    x,
                                                    y,
                                                    has_target: true,
                                                });
                                                cx.notify();
                                            })
                                            .ok();
                                        cx.stop_propagation();
                                    },
                                )
                        })
                        .collect::<Vec<_>>()
                })
                .track_scroll(&self.scroll)
                .flex_1()
                .min_h_0();
                pane = pane.child(rows);
            }
            ViewMode::Grid => {
                let entries = self.visible.clone();
                if entries.is_empty() {
                    let action = self.empty_action(cx);
                    return pane.child(empty_state_with(
                        icons::FOLDER_OPEN,
                        "This folder is empty",
                        "Nothing to show.",
                        action,
                    ));
                }
                let selection = self.selection.clone();
                let weak = cx.weak_entity();
                let mut grid = div()
                    .id("grid-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_4()
                    .flex()
                    .flex_wrap()
                    .gap_3();
                for (index, entry) in entries.iter().enumerate() {
                    let entry = entry.clone();
                    let is_selected = selection.iter().any(|path| path == &entry.path);
                    let weak = weak.clone();
                    let menu_weak = weak.clone();
                    let path = entry.path.clone();
                    let opened = entry.clone();
                    let color = ui::entry_color(&entry);
                    let is_dir = entry.kind == EntryKind::Directory;
                    let (folder_bg, ink) = if is_dir {
                        const PASTELS: [(u32, u32); 4] = [
                            (theme::FOLDER_AMBER, theme::ON_FOLDER_AMBER),
                            (theme::FOLDER_PERIWINKLE, theme::ON_FOLDER_PERIWINKLE),
                            (theme::FOLDER_ROSE, theme::ON_FOLDER_ROSE),
                            (theme::FOLDER_MINT, theme::ON_FOLDER_MINT),
                        ];
                        let slot =
                            entry.name.bytes().map(usize::from).sum::<usize>() % PASTELS.len();
                        PASTELS[slot]
                    } else {
                        (0, color)
                    };
                    let meta = if entry.kind == EntryKind::Directory {
                        "Folder".to_string()
                    } else {
                        match &entry.extension {
                            Some(ext) => {
                                format!("{} · {}", ext.to_uppercase(), format_bytes(entry.size))
                            }
                            None => format_bytes(entry.size),
                        }
                    };
                    grid = grid.child(
                        div()
                            .id(("tile", index))
                            .w(px(176.))
                            .h(px(136.))
                            .p_3()
                            .rounded(px(theme::RADIUS_LG))
                            .border_1()
                            .border_color(if is_selected {
                                rgba(theme::accent_alpha(0x66))
                            } else {
                                rgba((ink << 8) | 0x24)
                            })
                            .bg(if is_dir {
                                rgb(folder_bg)
                            } else {
                                rgba((color << 8) | 0x10)
                            })
                            .when(is_selected && !is_dir, |tile| {
                                tile.bg(rgba(theme::SELECTED))
                            })
                            .when(!is_selected, |tile| {
                                tile.hover(move |style| {
                                    style
                                        .bg(if is_dir {
                                            rgb(folder_bg)
                                        } else {
                                            rgba((color << 8) | 0x1c)
                                        })
                                        .border_color(rgba((ink << 8) | 0x40))
                                })
                            })
                            .cursor_pointer()
                            .active(|style| style.opacity(0.85))
                            .flex()
                            .flex_col()
                            .justify_between()
                            .gap_2()
                            .on_click(move |event: &ClickEvent, _window, cx| {
                                weak.update(cx, |this, cx| {
                                    this.select_click(index, path.clone(), event.modifiers());
                                    if event.click_count() == 2 {
                                        this.open_entry(opened.clone(), cx);
                                    }
                                    cx.notify();
                                })
                                .ok();
                            })
                            .on_mouse_down(
                                MouseButton::Right,
                                move |event: &MouseDownEvent, _window, cx| {
                                    let x = f32::from(event.position.x);
                                    let y = f32::from(event.position.y);
                                    menu_weak
                                        .update(cx, |this, cx| {
                                            this.select_only(index);
                                            this.context_menu = Some(ContextMenuState {
                                                x,
                                                y,
                                                has_target: true,
                                            });
                                            cx.notify();
                                        })
                                        .ok();
                                    cx.stop_propagation();
                                },
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .size(px(38.))
                                            .rounded_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(rgba((ink << 8) | 0x24))
                                            .child(icons::icon(ui::entry_icon(&entry), 18., ink)),
                                    )
                                    .child(
                                        div()
                                            .size(px(24.))
                                            .rounded_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .opacity(0.6)
                                            .child(icons::icon(
                                                icons::CHEVRON_RIGHT,
                                                13.,
                                                if is_dir { ink } else { theme::FAINT },
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(px(theme::FONT_BODY))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if is_dir {
                                                rgb(ink)
                                            } else {
                                                rgb(theme::TEXT)
                                            })
                                            .truncate()
                                            .child(entry.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(theme::FONT_TINY))
                                            .text_color(if is_dir {
                                                rgb(ink)
                                            } else {
                                                rgb(theme::FAINT)
                                            })
                                            .when(is_dir, |text| text.opacity(0.8))
                                            .child(meta),
                                    ),
                            ),
                    );
                }
                pane = pane.child(div().flex_1().min_h_0().flex().child(grid));
            }
        }
        pane
    }

    fn details_panel(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let target = if self.details_open { 1. } else { 0. };
        let entry = self.selected_entry().cloned();
        let content: AnyElement = match entry {
            Some(entry) => self.details_content(&entry, cx).into_any_element(),
            None => empty_details().into_any_element(),
        };

        div()
            .absolute()
            .top(px(8.))
            .right(px(8.))
            .bottom(px(8.))
            .overflow_hidden()
            .rounded(px(theme::RADIUS_LG))
            .bg(rgb(theme::POPOVER))
            .shadow_lg()
            .when(self.details_open, |panel| {
                panel.border_1().border_color(rgba(theme::BORDER))
            })
            .with_spring(
                "details-width",
                SpringAnimation::new(spring(320., 24., 1.)).to(target),
                |panel, position| panel.w(px(theme::DETAILS_W * position)),
            )
            .child(
                div()
                    .w(px(theme::DETAILS_W))
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(38.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .border_b_1()
                            .border_color(rgba(theme::BORDER_SOFT))
                            .text_size(px(theme::FONT_LABEL))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::MUTED))
                            .child("Details")
                            .child(ui::badge("GPUI"))
                            .child(div().flex_1())
                            .child(
                                div()
                                    .id("details-close")
                                    .size(px(22.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgba(theme::HOVER_STRONG)))
                                    .active(|style| style.opacity(0.7))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.details_open = false;
                                        cx.notify();
                                    }))
                                    .child(icons::icon(icons::X, 12., theme::MUTED)),
                            ),
                    )
                    .child(content)
                    .child(
                        div()
                            .h(px(44.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .px_3()
                            .border_t_1()
                            .border_color(rgba(theme::BORDER_SOFT))
                            .child(
                                div()
                                    .id("details-terminal")
                                    .h(px(30.))
                                    .w_full()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(rgba(theme::BORDER))
                                    .bg(rgb(theme::RAISED))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap_2()
                                    .cursor_pointer()
                                    .text_size(px(theme::FONT_UI))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::TEXT_SOFT))
                                    .hover(|style| {
                                        style
                                            .bg(rgb(theme::RAISED_HOVER))
                                            .border_color(rgba(theme::BORDER_STRONG))
                                    })
                                    .active(|style| style.opacity(0.8))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.open_terminal(cx);
                                    }))
                                    .child(icons::icon(icons::TERMINAL, 14., theme::ACCENT_SOFT))
                                    .child("Open in Terminal"),
                            ),
                    ),
            )
    }

    fn details_content(&mut self, entry: &EntryInfo, cx: &mut Context<Self>) -> Stateful<Div> {
        let color = ui::entry_color(entry);
        let path = entry.path.clone();
        let reveal_target = entry.path.clone();
        let open_entry = entry.clone();

        div()
            .id("details-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2()
            .px_3()
            .pb_3()
            .child(
                div()
                    .relative()
                    .mt_3()
                    .h(px(128.))
                    .w_full()
                    .rounded(px(theme::RADIUS_LG))
                    .border_1()
                    .border_color(rgba(theme::BORDER))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgba((color << 8) | 0x12))
                    .child(ui::entry_badge(entry, 56.))
                    .when_some(entry.extension.clone(), |card, extension| {
                        card.child(
                            div()
                                .absolute()
                                .top(px(8.))
                                .right(px(8.))
                                .px_1p5()
                                .py_0p5()
                                .rounded_full()
                                .bg(rgba(theme::BORDER_SOFT))
                                .text_size(px(theme::FONT_TINY))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme::FAINT))
                                .child(extension.to_uppercase()),
                        )
                    }),
            )
            .child(
                div()
                    .font_family(theme::DISPLAY_FONT)
                    .text_size(px(theme::FONT_TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT))
                    .line_clamp(2)
                    .child(entry.name.clone()),
            )
            .child(
                div()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::MUTED))
                    .child(ui::type_label(entry)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("details-quick-look")
                            .h(px(30.))
                            .flex_1()
                            .rounded(px(theme::RADIUS_SM))
                            .border_1()
                            .border_color(rgba(theme::accent_alpha(0x40)))
                            .bg(rgba(theme::ACCENT_WASH))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_1()
                            .cursor_pointer()
                            .text_size(px(theme::FONT_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::ACCENT_SOFT))
                            .hover(|style| style.bg(rgba(theme::accent_alpha(0x26))))
                            .active(|style| style.opacity(0.8))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.open_quick_look(cx);
                            }))
                            .child(icons::icon(icons::EYE, 13., theme::ACCENT_SOFT))
                            .child("Quick look")
                            .child(ui::kbd("space")),
                    )
                    .child(
                        ui::icon_button("details-open", icons::EXTERNAL_LINK, false).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.open_entry(open_entry.clone(), cx);
                            }),
                        ),
                    )
                    .child(
                        ui::icon_button("details-reveal", icons::FOLDER_SEARCH, false).on_click(
                            cx.listener({
                                let target = reveal_target.clone();
                                move |_this, _: &ClickEvent, _, _cx| {
                                    reveal_path(&target);
                                }
                            }),
                        ),
                    )
                    .child(
                        ui::icon_button("details-copy", icons::COPY, false).on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.copy_path(path.clone(), cx);
                            },
                        )),
                    ),
            )
            .when(entry.hidden || entry.readonly || entry.symlink, |panel| {
                panel.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .when(entry.hidden, |badges| badges.child(ui::badge("Hidden")))
                        .when(entry.readonly, |badges| {
                            badges.child(ui::badge("Read-only"))
                        })
                        .when(entry.symlink, |badges| badges.child(ui::badge("Symlink"))),
                )
            })
            .child(
                div()
                    .mt_2()
                    .flex()
                    .flex_col()
                    .child(group_label("FILE"))
                    .child(ui::meta_row(
                        "Kind",
                        if entry.kind == EntryKind::Directory {
                            "Folder"
                        } else {
                            "File"
                        },
                    ))
                    .child(ui::meta_row(
                        "Size",
                        if entry.kind == EntryKind::Directory {
                            "—".to_string()
                        } else {
                            format_bytes(entry.size)
                        },
                    ))
                    .when_some(entry.extension.clone(), |meta, extension| {
                        meta.child(ui::meta_row("Extension", format!(".{extension}")))
                    }),
            )
            .child(
                div()
                    .mt_2()
                    .flex()
                    .flex_col()
                    .child(group_label("DATES"))
                    .child(ui::meta_row("Modified", format_date(entry.modified_ms)))
                    .child(ui::meta_row("Created", format_date(entry.created_ms))),
            )
            .child(
                div()
                    .mt_2()
                    .flex()
                    .flex_col()
                    .child(group_label("LOCATION"))
                    .child(ui::meta_row_mono("Path", entry.path.clone())),
            )
    }

    fn dock(&mut self, cx: &mut Context<Self>) -> Div {
        let shown = self.visible.len();
        let size: u64 = self
            .visible
            .iter()
            .filter(|entry| entry.kind == EntryKind::File)
            .map(|entry| entry.size)
            .sum();

        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_3()
            .pb_3()
            .child(
                div()
                    .rounded_full()
                    .bg(rgb(theme::POPOVER))
                    .shadow_sm()
                    .px_4()
                    .py_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().size(px(8.)).rounded_full().bg(rgb(theme::ACCENT)))
                    .child(
                        div()
                            .text_size(px(theme::FONT_UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT))
                            .child("GPUI-CE"),
                    )
                    .child(
                        div()
                            .font_family(theme::MONO_FONT)
                            .font_features(ui::tnum())
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::MUTED))
                            .child(format!("{shown} items · {}", format_bytes(size))),
                    ),
            )
            .child(
                div()
                    .rounded_full()
                    .bg(rgb(theme::POPOVER))
                    .shadow_sm()
                    .p(px(4.))
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        dock_button(
                            "dock-explorer",
                            icons::FOLDER,
                            theme::FOLDER_PERIWINKLE,
                            theme::ON_FOLDER_PERIWINKLE,
                            true,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.set_page(AppPage::Explorer, cx);
                        })),
                    )
                    .child(
                        dock_button(
                            "dock-disk",
                            icons::HARD_DRIVE,
                            theme::FOLDER_AMBER,
                            theme::ON_FOLDER_AMBER,
                            false,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.open_disk_usage(cx);
                        })),
                    )
                    .child(
                        dock_button(
                            "dock-media",
                            icons::VIDEO,
                            theme::FOLDER_ROSE,
                            theme::ON_FOLDER_ROSE,
                            false,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.open_quick_look(cx);
                        })),
                    )
                    .child(
                        dock_button(
                            "dock-uninstall",
                            icons::PACKAGE,
                            theme::FOLDER_MINT,
                            theme::ON_FOLDER_MINT,
                            false,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.set_page(AppPage::Uninstaller, cx);
                        })),
                    ),
            )
            .child(
                div()
                    .rounded_full()
                    .bg(rgb(theme::POPOVER))
                    .shadow_sm()
                    .px_4()
                    .py_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icons::icon(icons::TERMINAL, 15., theme::ACCENT))
                    .child(
                        div()
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::MUTED))
                            .child("IFileOperation"),
                    )
                    .child(
                        div()
                            .id("dock-paste")
                            .rounded_full()
                            .px_2()
                            .py_1()
                            .cursor_pointer()
                            .text_size(px(theme::FONT_UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::ACCENT))
                            .hover(|style| style.bg(rgba(theme::ACCENT_WASH)))
                            .active(|style| style.opacity(0.8))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.paste(cx)))
                            .child("Paste"),
                    ),
            )
    }

    fn palette(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let items = self.filtered_palette();
        let active = self.palette_active.min(items.len().saturating_sub(1));
        let query = self.palette_query.clone();
        let placeholder = query.is_empty();
        let mut list = div()
            .id("palette-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_1p5();

        for (index, item) in items.iter().enumerate() {
            let is_active = index == active;
            let icon = item.icon;
            let label = item.label.clone();
            let hint = item.hint.clone();
            list = list.child(
                div()
                    .id(("palette-item", index))
                    .h(px(38.))
                    .px_2()
                    .rounded(px(theme::RADIUS_SM))
                    .border_1()
                    .border_color(if is_active {
                        rgba(theme::accent_alpha(0x33))
                    } else {
                        rgba(0x00000000)
                    })
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .when(is_active, |row| row.bg(rgba(theme::SELECTED)))
                    .when(!is_active, |row| {
                        row.hover(|style| style.bg(rgba(theme::HOVER)))
                    })
                    .active(|style| style.opacity(0.85))
                    .transitions(|transitions| transitions.bg(millis(theme::MOTION_FAST)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.palette_active = index;
                        this.run_palette(cx);
                    }))
                    .child(icons::icon(
                        icon,
                        15.,
                        if is_active {
                            theme::ACCENT_SOFT
                        } else {
                            theme::MUTED
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::TEXT_SOFT))
                            .child(label),
                    )
                    .child(
                        div()
                            .max_w(px(200.))
                            .truncate()
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::FAINT))
                            .child(hint),
                    ),
            );
        }

        if items.is_empty() {
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .py_8()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::FAINT))
                    .child(icons::icon(icons::SEARCH, 20., theme::FAINT))
                    .child("No matching places or commands"),
            );
        }

        let panel = div()
            .w(px(600.))
            .max_h(px(440.))
            .rounded(px(theme::RADIUS_XL))
            .border_1()
            .border_color(rgba(theme::BORDER_STRONG))
            .bg(rgb(theme::POPOVER))
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .with_animation(
                ("palette-in", self.palette_open as usize),
                Animation::new(millis(theme::MOTION_BASE)).with_easing(ease_out_quint()),
                |panel, delta| panel.opacity(delta).mt(px(8. * (1. - delta))),
            )
            .child(
                div()
                    .h(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .border_b_1()
                    .border_color(rgba(theme::BORDER_SOFT))
                    .child(icons::icon(icons::SEARCH, 16., theme::FAINT))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(theme::FONT_BODY))
                            .text_color(if placeholder {
                                rgb(theme::FAINT)
                            } else {
                                rgb(theme::TEXT)
                            })
                            .child(if placeholder {
                                "Jump to a folder or run a command…".to_string()
                            } else {
                                query.clone()
                            }),
                    )
                    .child(div().w(px(1.)).h(px(14.)).bg(rgb(theme::ACCENT_SOFT)))
                    .child(ui::kbd("esc")),
            )
            .child(list)
            .child(
                div()
                    .h(px(30.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .border_t_1()
                    .border_color(rgba(theme::BORDER_SOFT))
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::FAINT))
                    .child(ui::kbd("↑↓"))
                    .child("navigate")
                    .child(ui::kbd("↵"))
                    .child("open")
                    .child(ui::kbd("esc"))
                    .child("close")
                    .child(div().flex_1())
                    .child(format!("{} results", items.len())),
            );

        div()
            .id("palette-screen")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .flex()
            .justify_center()
            .items_center()
            .bg(rgba(theme::SCRIM))
            .child(panel)
    }
}

impl Render for ExplorerApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let canvas: AnyElement = match self.page {
            AppPage::Explorer => div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(self.address_bar(cx))
                .child(self.command_bar(cx))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .child(self.file_pane(cx))
                        .child(self.details_panel(cx)),
                )
                .into_any_element(),
            AppPage::Uninstaller => self.uninstaller_view(cx).into_any_element(),
        };
        div()
            .id("root")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::BG))
            .text_color(rgb(theme::TEXT))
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
                            .border_color(rgba(theme::BORDER_SOFT))
                            .bg(rgb(theme::POPOVER))
                            .child(canvas),
                    ),
            )
            .when_some(self.notice.clone(), |root, notice| {
                root.child(
                    div()
                        .h(px(26.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .bg(rgba(theme::ACCENT_WASH))
                        .border_t_1()
                        .border_color(rgba(theme::accent_alpha(0x33)))
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::ACCENT_SOFT))
                        .child(icons::icon(icons::INFO, 12., theme::ACCENT_SOFT))
                        .child(div().flex_1().min_w_0().truncate().child(notice))
                        .child(
                            div()
                                .id("notice-close")
                                .size(px(18.))
                                .rounded(px(theme::RADIUS_XS))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|style| style.bg(rgba(theme::HOVER_STRONG)))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.notice = None;
                                    cx.notify();
                                }))
                                .child(icons::icon(icons::X, 11., theme::ACCENT_SOFT)),
                        ),
                )
            })
            .child(self.dock(cx))
            .when(self.sort_menu_open, |root| {
                root.child(deferred(self.sort_overlay(cx)))
            })
            .when(self.scan_open, |root| {
                root.child(deferred(self.disk_usage_view(cx)))
            })
            .when(self.context_menu.is_some(), |root| {
                root.child(deferred(self.context_menu_view(cx)))
            })
            .when(self.quick_look.is_some(), |root| {
                root.child(deferred(self.quick_look_view(cx)))
            })
            .when(self.palette_open, |root| {
                root.child(deferred(self.palette(cx)))
            })
    }
}

fn file_row(entry: &EntryInfo, index: usize, selected: bool) -> Stateful<Div> {
    div()
        .id(("row", index))
        .h(px(theme::ROW_H))
        .mx_2()
        .px_2()
        .rounded(px(theme::RADIUS_MD))
        .flex_none()
        .flex()
        .items_center()
        .gap_2p5()
        .border_1()
        .border_color(if selected {
            rgba(theme::accent_alpha(0x33))
        } else {
            rgba(0x00000000)
        })
        .when(selected, |row| row.bg(rgba(theme::SELECTED)))
        .when(!selected, |row| {
            row.hover(|style| {
                style
                    .bg(rgba(theme::HOVER))
                    .border_color(rgba(theme::BORDER))
            })
        })
        .transitions(|transitions| transitions.bg(millis(theme::MOTION_FAST)))
        .child(ui::entry_badge(entry, 26.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(theme::FONT_BODY))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if entry.hidden {
                    rgb(theme::DIM)
                } else {
                    rgb(theme::TEXT)
                })
                .child(entry.name.clone()),
        )
        .child(
            div()
                .w(px(COL_MODIFIED))
                .flex_none()
                .text_size(px(theme::FONT_META))
                .font_features(ui::tnum())
                .text_color(rgb(theme::MUTED))
                .child(format_date(entry.modified_ms)),
        )
        .child(
            div()
                .w(px(COL_TYPE))
                .flex_none()
                .truncate()
                .text_size(px(theme::FONT_META))
                .text_color(rgb(theme::MUTED))
                .child(ui::type_label(entry)),
        )
        .child(
            div()
                .w(px(COL_SIZE))
                .flex_none()
                .flex()
                .justify_end()
                .text_size(px(theme::FONT_META))
                .font_features(ui::tnum())
                .text_color(rgb(theme::MUTED))
                .child(if entry.kind == EntryKind::Directory {
                    "—".to_string()
                } else {
                    format_bytes(entry.size)
                }),
        )
}

fn sidebar_item(
    id: impl Into<ElementId>,
    label: &str,
    icon: &'static [u8],
    active: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(34.))
        .w_full()
        .px_3()
        .rounded_full()
        .border_1()
        .border_color(if active {
            rgba(theme::accent_alpha(0x33))
        } else {
            rgba(0x00000000)
        })
        .flex()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(theme::FONT_UI))
        .text_color(if active {
            rgb(theme::TEXT)
        } else {
            rgb(theme::MUTED)
        })
        .when(active, |item| item.bg(rgba(theme::ACCENT_WASH)))
        .when(!active, |item| {
            item.hover(|style| {
                style
                    .bg(rgba(theme::HOVER))
                    .text_color(rgb(theme::TEXT_SOFT))
            })
        })
        .transitions(|transitions| transitions.bg(millis(theme::MOTION_FAST)))
        .child(icons::icon(
            icon,
            16.,
            if active {
                theme::ACCENT_SOFT
            } else {
                theme::SLATE
            },
        ))
        .child(label.to_string())
}

fn empty_state(icon: &'static [u8], title: &str, hint: &str) -> Div {
    empty_state_inner(icon, title, hint, None)
}

fn empty_state_with(icon: &'static [u8], title: &str, hint: &str, action: AnyElement) -> Div {
    empty_state_inner(icon, title, hint, Some(action))
}

fn empty_state_inner(
    icon: &'static [u8],
    title: &str,
    hint: &str,
    action: Option<AnyElement>,
) -> Div {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .p_8()
        .child(
            div()
                .size(px(48.))
                .rounded(px(theme::RADIUS_XL))
                .border_1()
                .border_color(rgba(theme::BORDER))
                .bg(rgba(theme::BORDER_SOFT))
                .flex()
                .items_center()
                .justify_center()
                .child(icons::icon(icon, 22., theme::FAINT)),
        )
        .child(
            div()
                .font_family(theme::DISPLAY_FONT)
                .text_size(px(theme::FONT_BODY))
                .text_color(rgb(theme::MUTED))
                .child(title.to_string()),
        )
        .child(
            div()
                .text_size(px(theme::FONT_META))
                .text_color(rgb(theme::FAINT))
                .child(hint.to_string()),
        )
        .when_some(action, |state, action| {
            state.child(div().mt_1().child(action))
        })
}

fn dock_button(
    id: &'static str,
    icon: &'static [u8],
    background: u32,
    foreground: u32,
    active: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(38.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(background))
        .cursor_pointer()
        .when(active, |button| {
            button
                .border_2()
                .border_color(rgba(theme::accent_alpha(0x66)))
        })
        .when(!active, |button| {
            button.hover(|style| style.opacity(0.9))
        })
        .active(|style| style.opacity(0.8))
        .child(icons::icon(icon, 18., foreground))
}

fn app_meta(app: &InstalledApp) -> String {
    let mut parts = Vec::new();
    if let Some(size) = app.estimated_size {
        parts.push(format_bytes(size));
    }
    if let Some(version) = &app.version {
        parts.push(format!("v{version}"));
    }
    if let Some(publisher) = &app.publisher {
        parts.push(publisher.clone());
    }
    parts.push(match app.scope {
        InstallScope::Machine => "Machine".to_string(),
        InstallScope::User => "User".to_string(),
    });
    parts.join(" · ")
}

fn app_tone(index: usize) -> (u32, u32) {
    const TONES: [(u32, u32); 4] = [
        (theme::FOLDER_PERIWINKLE, theme::ON_FOLDER_PERIWINKLE),
        (theme::FOLDER_AMBER, theme::ON_FOLDER_AMBER),
        (theme::FOLDER_ROSE, theme::ON_FOLDER_ROSE),
        (theme::FOLDER_MINT, theme::ON_FOLDER_MINT),
    ];
    TONES[index % TONES.len()]
}

fn confidence_badge(confidence: u8) -> Div {
    let (background, foreground) = if confidence >= 90 {
        (theme::FOLDER_MINT, theme::ON_FOLDER_MINT)
    } else if confidence >= 70 {
        (theme::FOLDER_AMBER, theme::ON_FOLDER_AMBER)
    } else {
        (theme::FOLDER_ROSE, theme::ON_FOLDER_ROSE)
    };
    div()
        .flex_none()
        .rounded_full()
        .px_1p5()
        .py_0p5()
        .bg(rgb(background))
        .text_size(px(theme::FONT_TINY))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(foreground))
        .child(format!("{confidence}%"))
}

fn menu_divider() -> Div {
    div().my_1().h(px(1.)).bg(rgba(theme::BORDER_SOFT))
}

fn group_label(label: &'static str) -> Div {
    div()
        .pt_2()
        .pb_1()
        .text_size(px(theme::FONT_TINY))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme::FAINT))
        .child(label)
}

fn empty_details() -> Div {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .p_6()
        .child(
            div()
                .size(px(42.))
                .rounded(px(theme::RADIUS_LG))
                .border_1()
                .border_color(rgba(theme::BORDER))
                .bg(rgba(theme::BORDER_SOFT))
                .flex()
                .items_center()
                .justify_center()
                .child(icons::icon(icons::MOUSE_POINTER, 18., theme::FAINT)),
        )
        .child(
            div()
                .text_size(px(theme::FONT_META))
                .text_color(rgb(theme::FAINT))
                .child("Select a file or folder to inspect it."),
        )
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

fn collect_largest<'a>(node: &'a ScanNode, out: &mut Vec<&'a ScanNode>) {
    for child in &node.children {
        out.push(child);
        if child.is_dir {
            collect_largest(child, out);
        }
    }
}

fn disk_usage_body(scan: &ScanResult, cx: &mut Context<ExplorerApp>) -> AnyElement {
    let mut items = Vec::new();
    collect_largest(&scan.root, &mut items);
    items.sort_by(|a, b| b.size.cmp(&a.size));
    items.truncate(12);
    let max = items.first().map(|item| item.size).unwrap_or(1).max(1);

    let palette = [
        theme::ACCENT,
        theme::AMBER,
        theme::VIOLET,
        theme::EMERALD,
        theme::CYAN,
        theme::PINK,
        theme::ORANGE,
        theme::SLATE,
    ];
    let total = scan.total.max(1);
    let mut segments: Vec<(&str, u64, u32)> = scan
        .root
        .children
        .iter()
        .take(8)
        .enumerate()
        .map(|(index, child)| (child.name.as_str(), child.size, palette[index % palette.len()]))
        .collect();
    let covered: u64 = segments.iter().map(|(_, size, _)| *size).sum();
    if covered < scan.total {
        segments.push(("Other", scan.total - covered, theme::FAINT));
    }

    div()
        .id("disk-usage-scroll")
        .size_full()
        .overflow_y_scroll()
        .p_5()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            div()
                .flex()
                .items_end()
                .gap_3()
                .child(
                    div()
                        .font_family(theme::DISPLAY_FONT)
                        .text_size(px(theme::FONT_DISPLAY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT))
                        .child(format_bytes(scan.total)),
                )
                .child(
                    div()
                        .pb_1()
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::FAINT))
                        .child(format!(
                            "{} files · {} folders · {} ms",
                            scan.files,
                            scan.dirs,
                            scan.elapsed.as_millis()
                        )),
                ),
        )
        .when(scan.truncated, |body| {
            body.child(
                div()
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::AMBER))
                    .child("Scan hit the entry limit; sizes below that point are partial."),
            )
        })
        .when(scan.errors > 0, |body| {
            body.child(
                div()
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::ROSE))
                    .child(format!("{} items could not be read", scan.errors)),
            )
        })
        .child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(group_label("WHERE THE SPACE WENT"))
                .child(
                    div()
                        .h(px(10.))
                        .w_full()
                        .rounded_full()
                        .overflow_hidden()
                        .bg(rgba(theme::TRACK))
                        .flex()
                        .children(segments.iter().map(|(_, size, color)| {
                            div()
                                .h_full()
                                .bg(rgb(*color))
                                .w(relative(*size as f32 / total as f32))
                        })),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .children(segments.iter().map(|(name, size, color)| {
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(div().size(px(6.)).rounded_full().bg(rgb(*color)))
                                .child(
                                    div()
                                        .text_size(px(theme::FONT_TINY))
                                        .text_color(rgb(theme::TEXT_SOFT))
                                        .child((*name).to_string()),
                                )
                                .child(
                                    div()
                                        .font_features(ui::tnum())
                                        .text_size(px(theme::FONT_TINY))
                                        .text_color(rgb(theme::FAINT))
                                        .child(format_bytes(*size)),
                                )
                        })),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .child(group_label("LARGEST ITEMS"))
                .children(items.iter().enumerate().map(|(index, item)| {
                    let ratio = item.size as f32 / max as f32;
                    let path = item.path.clone();
                    let is_dir = item.is_dir;
                    div()
                        .id(("usage-item", index))
                        .h(px(34.))
                        .px_2()
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgba(theme::HOVER)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.scan_open = false;
                            this.scan_running = false;
                            this.scan_task = None;
                            if is_dir {
                                this.navigate(path.clone(), cx);
                            } else {
                                let parent = Path::new(&path)
                                    .parent()
                                    .map(|parent| parent.to_string_lossy().to_string())
                                    .unwrap_or_else(|| path.clone());
                                this.navigate(parent, cx);
                                this.selection = vec![path.clone()];
                                this.anchor = None;
                            }
                            cx.notify();
                        }))
                        .child(icons::icon(
                            if item.is_dir { icons::FOLDER } else { icons::FILE },
                            14.,
                            if item.is_dir { theme::AMBER } else { theme::SLATE },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::FONT_UI))
                                        .text_color(rgb(theme::TEXT_SOFT))
                                        .child(item.name.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::FONT_TINY))
                                        .text_color(rgb(theme::FAINT))
                                        .child(item.path.clone()),
                                ),
                        )
                        .child(
                            div()
                                .w(px(120.))
                                .flex_none()
                                .flex()
                                .flex_col()
                                .items_end()
                                .gap_1()
                                .child(
                                    div()
                                        .font_features(ui::tnum())
                                        .text_size(px(theme::FONT_META))
                                        .text_color(rgb(theme::MUTED))
                                        .child(format_bytes(item.size)),
                                )
                                .child(
                                    div()
                                        .h(px(3.))
                                        .w_full()
                                        .rounded_full()
                                        .bg(rgba(theme::TRACK))
                                        .child(
                                            div()
                                                .h_full()
                                                .rounded_full()
                                                .bg(rgb(theme::ACCENT))
                                                .w(relative(ratio)),
                                        ),
                                ),
                        )
                })),
        )
        .into_any_element()
}

fn quick_look_body(entry: &EntryInfo) -> QuickLookBody {
    if entry.kind == EntryKind::Directory {
        return QuickLookBody::Folder;
    }
    const LIMIT: u64 = 64 * 1024;
    let truncated = entry.size > LIMIT;
    let bytes = if truncated {
        match std::fs::File::open(&entry.path) {
            Ok(file) => {
                use std::io::Read;
                let mut buffer = Vec::new();
                match file.take(LIMIT).read_to_end(&mut buffer) {
                    Ok(_) => buffer,
                    Err(error) => return QuickLookBody::Error(error.to_string()),
                }
            }
            Err(error) => return QuickLookBody::Error(error.to_string()),
        }
    } else {
        match std::fs::read(&entry.path) {
            Ok(bytes) => bytes,
            Err(error) => return QuickLookBody::Error(error.to_string()),
        }
    };
    if bytes.iter().take(8192).any(|byte| *byte == 0) {
        return QuickLookBody::Binary;
    }
    match String::from_utf8(bytes) {
        Ok(mut text) => {
            if truncated {
                text.push_str("\n\n… preview truncated …");
            }
            QuickLookBody::Text(text)
        }
        Err(_) => QuickLookBody::Binary,
    }
}

fn quick_look_note(icon: &'static [u8], color: u32, title: &str, hint: &str) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .p_8()
        .child(
            div()
                .size(px(64.))
                .rounded(px(theme::RADIUS_LG))
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba((color << 8) | 0x12))
                .border_1()
                .border_color(rgba((color << 8) | 0x20))
                .child(icons::icon(icon, 30., color)),
        )
        .child(
            div()
                .text_size(px(theme::FONT_UI))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::TEXT_SOFT))
                .child(title.to_string()),
        )
        .child(
            div()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::FAINT))
                .child(hint.to_string()),
        )
        .into_any_element()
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

fn copy_path(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_path(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(from, to)?;
    }
    Ok(())
}

fn move_path(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(_) => {
            copy_path(from, to)?;
            remove_path(from)
        }
    }
}

fn remove_path(path: &Path) -> std::io::Result<()> {
    if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

fn same_path(a: &str, b: &str) -> bool {
    a.trim_end_matches(['\\', '/'])
        .eq_ignore_ascii_case(b.trim_end_matches(['\\', '/']))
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

fn reveal_path(path: &str) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer")
            .arg(format!("/select,{path}"))
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(parent) = std::path::Path::new(path).parent() {
            let _ = std::process::Command::new("xdg-open").arg(parent).spawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
