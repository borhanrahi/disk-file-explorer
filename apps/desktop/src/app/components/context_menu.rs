//! Right-click menu for files, folders and empty space.

use std::path::Path;
use std::time::Duration;

use gpui::{
    ClickEvent, Context, Div, InteractiveElement, MouseButton, MouseDownEvent, ParentElement,
    Stateful, StatefulInteractiveElement, Styled, anchored, div, point, prelude::*, px, rgb, rgba,
};

use crate::app::{
    AppPage, ContextAction, ContextSubmenu, ExplorerApp, FileClipboard, FileClipboardMode,
    blank_bitmap, menu_divider, open_path, same_path, trash_or_delete,
};
use crate::icons;
use crate::{theme, ui};

impl ExplorerApp {
    fn run_context_action(
        &mut self,
        action: ContextAction,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let target = self
            .context_menu
            .as_ref()
            .and_then(|menu| menu.target.clone());
        self.context_menu = None;
        if let Some(target) = target {
            self.run_target_action(action, target, window, cx);
            cx.notify();
            return;
        }
        match action {
            ContextAction::Open => self.open_selected(cx),
            ContextAction::NewTab => {
                let selected = self.selected_entry().map(|entry| entry.path.clone());
                let target = match selected {
                    Some(path) if std::path::Path::new(&path).is_dir() => path,
                    Some(path) => std::path::Path::new(&path)
                        .parent()
                        .map(|parent| parent.to_string_lossy().to_string())
                        .unwrap_or_else(|| self.current_path()),
                    None => self.current_path(),
                };
                self.new_tab(cx);
                self.navigate(target, cx);
            }
            ContextAction::ContainingFolder => {
                if let Some(entry) = self.selected_entry().cloned() {
                    let parent = std::path::Path::new(&entry.path)
                        .parent()
                        .map(|parent| parent.to_string_lossy().to_string())
                        .unwrap_or_else(|| self.current_path());
                    if !same_path(&parent, &self.current_path()) {
                        self.navigate(parent.clone(), cx);
                    }
                    self.set_page(AppPage::Explorer, cx);
                    self.pane_mut().selection = vec![entry.path.clone()];
                    self.pane_mut().anchor = None;
                    self.refresh_visible();
                    self.notice = Some(format!("Showing {} in {}", entry.name, parent));
                }
            }
            ContextAction::OpenWith => {
                if let Some(entry) = self.selected_entry() {
                    open_with(&entry.path);
                }
            }
            ContextAction::Properties => self.open_selected_properties(cx),
            ContextAction::ShellMenu => {
                let paths: Vec<String> = if self.pane().selection.is_empty() {
                    vec![self.current_path()]
                } else {
                    self.pane().selection.clone()
                };
                self.open_shell_menu(paths, window, cx);
            }
            ContextAction::QuickLook => self.open_quick_look(cx),
            ContextAction::Rename => self.begin_rename(cx),
            ContextAction::Copy => self.copy_selection(false, cx),
            ContextAction::Cut => self.copy_selection(true, cx),
            ContextAction::Paste => self.paste(cx),
            ContextAction::Delete => self.delete_selected(cx),
            ContextAction::Restore => self.restore_selection(cx),
            ContextAction::Purge => self.request_purge_selection(cx),
            ContextAction::EmptyRecycle => self.request_empty_recycle(cx),
            ContextAction::CopyPath => {
                let path = self
                    .selected_entry()
                    .map(|entry| entry.path.clone())
                    .unwrap_or_else(|| self.current_path());
                self.copy_path(path, cx);
            }
            ContextAction::Reveal => {
                if let Some(entry) = self.selected_entry() {
                    let path = entry.path.clone();
                    self.reveal_in_new_tab(path, cx);
                }
            }
            ContextAction::Extract => self.extract_selected(cx),
            ContextAction::PlayMedia => self.play_media_selected(cx),
            ContextAction::AddToZip => {
                self.add_selection_to_archive(dfe_vfs::ArchiveFormat::Zip, cx)
            }
            ContextAction::AddTo7z => {
                self.add_selection_to_archive(dfe_vfs::ArchiveFormat::SevenZ, cx)
            }
            ContextAction::AddToTarZst => {
                self.add_selection_to_archive(dfe_vfs::ArchiveFormat::TarZst, cx)
            }
            ContextAction::AddToRar => {
                self.add_selection_to_archive(dfe_vfs::ArchiveFormat::Rar, cx)
            }
            ContextAction::Convert => self.open_convert(cx),
            ContextAction::Organize => self.open_organizer(cx),
            ContextAction::AddToShelf => self.shelf_add_selection(cx),
            ContextAction::SendToDevice => {
                let paths = self.pane().selection.clone();
                self.open_nearby_send(paths, cx);
            }
            ContextAction::NewFolder => self.new_folder(cx),
            ContextAction::NewFile => self.new_file(cx),
            ContextAction::NewMarkdown => self.new_file_with("New note", "md", b"# New note\n", cx),
            ContextAction::NewJson => self.new_file_with("New file", "json", b"{}\n", cx),
            ContextAction::NewBitmap => self.new_file_with("New image", "bmp", &blank_bitmap(), cx),
            ContextAction::DiskAnalyzer => self.open_disk_analyzer(cx),
            ContextAction::Storage => self.open_storage(cx),
            ContextAction::JunkCleaner => self.open_junk_cleaner(cx),
            ContextAction::Terminal => self.open_terminal(cx),
            ContextAction::Refresh => self.refresh(cx),
        }
        cx.notify();
    }

    /// Actions for a menu opened on a row outside the current listing (the
    /// analyzer or storage pages). Nothing navigates unless the action says so.
    fn run_target_action(
        &mut self,
        action: ContextAction,
        target: String,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let parent = std::path::Path::new(&target)
            .parent()
            .map(|parent| parent.to_string_lossy().to_string())
            .unwrap_or_else(|| self.current_path());
        let is_dir = std::path::Path::new(&target).is_dir();
        match action {
            ContextAction::Open => {
                if is_dir {
                    self.navigate(target, cx);
                    self.set_page(AppPage::Explorer, cx);
                } else {
                    open_path(&target);
                }
            }
            ContextAction::NewTab => {
                self.new_tab(cx);
                self.navigate(if is_dir { target } else { parent }, cx);
                self.set_page(AppPage::Explorer, cx);
            }
            ContextAction::ContainingFolder => {
                self.navigate(parent.clone(), cx);
                self.set_page(AppPage::Explorer, cx);
                self.pane_mut().selection = vec![target.clone()];
                self.pane_mut().anchor = None;
                self.refresh_visible();
            }
            ContextAction::OpenWith => open_with(&target),
            ContextAction::NewFile
            | ContextAction::NewMarkdown
            | ContextAction::NewJson
            | ContextAction::NewBitmap
            | ContextAction::DiskAnalyzer
            | ContextAction::Storage
            | ContextAction::JunkCleaner => {}
            ContextAction::Properties => {
                self.navigate(parent, cx);
                self.pane_mut().selection = vec![target];
                self.pane_mut().anchor = None;
                self.set_page(AppPage::Explorer, cx);
                self.open_selected_properties(cx);
            }
            ContextAction::ShellMenu => self.open_shell_menu(vec![target], window, cx),
            ContextAction::QuickLook => {
                self.navigate(parent, cx);
                self.pane_mut().selection = vec![target];
                self.pane_mut().anchor = None;
                self.set_page(AppPage::Explorer, cx);
                self.open_quick_look(cx);
            }
            ContextAction::Rename => {
                self.navigate(parent, cx);
                self.pane_mut().selection = vec![target];
                self.pane_mut().anchor = None;
                self.set_page(AppPage::Explorer, cx);
                self.begin_rename(cx);
            }
            ContextAction::Copy | ContextAction::Cut => {
                let mode = if matches!(action, ContextAction::Cut) {
                    FileClipboardMode::Cut
                } else {
                    FileClipboardMode::Copy
                };
                self.file_clipboard = Some(FileClipboard {
                    paths: vec![target.clone()],
                    mode,
                });
                self.notice = Some(format!(
                    "{} {}",
                    if mode == FileClipboardMode::Cut {
                        "Cut"
                    } else {
                        "Copied"
                    },
                    target
                ));
            }
            ContextAction::Delete => {
                self.notice = Some(match trash_or_delete(&target) {
                    Ok(true) => format!("Moved {target} to the Recycle Bin"),
                    Ok(false) => format!("Deleted {target} permanently"),
                    Err(error) => format!("Could not delete {target}: {error}"),
                });
                self.scan_cache.clear();
                let _ = self.tab_mut().load();
                self.refresh_visible();
                if matches!(self.page, AppPage::DiskAnalyzer | AppPage::Storage) {
                    self.rescan(cx);
                }
            }
            ContextAction::CopyPath => self.copy_path(target, cx),
            ContextAction::Reveal => self.reveal_in_new_tab(target, cx),
            ContextAction::Extract => self.extract_target(target, cx),
            ContextAction::PlayMedia => self.open_media_file(target, cx),
            ContextAction::AddToShelf => self.shelf_add_path(&target, cx),
            ContextAction::SendToDevice => self.open_nearby_send(vec![target], cx),
            ContextAction::AddToZip
            | ContextAction::AddTo7z
            | ContextAction::AddToTarZst
            | ContextAction::AddToRar
            | ContextAction::Paste
            | ContextAction::NewFolder
            | ContextAction::Convert
            | ContextAction::Organize
            | ContextAction::Restore
            | ContextAction::Purge
            | ContextAction::EmptyRecycle
            | ContextAction::Terminal
            | ContextAction::Refresh => {}
        }
    }

    /// Show an item inside its folder, in a new tab of this app.
    pub(crate) fn reveal_in_new_tab(&mut self, path: String, cx: &mut Context<Self>) {
        let parent = std::path::Path::new(&path)
            .parent()
            .map(|parent| parent.to_string_lossy().to_string())
            .unwrap_or_else(|| self.current_path());
        self.new_tab(cx);
        self.navigate(parent, cx);
        self.pane_mut().selection = vec![path];
        self.pane_mut().anchor = None;
        self.set_page(AppPage::Explorer, cx);
        cx.notify();
    }

    /// Show the real Explorer menu for `paths`; it blocks until it closes.
    fn open_shell_menu(
        &mut self,
        paths: Vec<String>,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let Some(hwnd) = crate::app::components::media::window_hwnd(window) else {
            return;
        };
        let (x, y) = self
            .context_menu
            .as_ref()
            .map(|menu| (menu.x as i32, menu.y as i32))
            .unwrap_or((0, 0));
        self.context_menu = None;
        cx.notify();
        dfe_vfs::shell::show_shell_context_menu(hwnd, x, y, &paths);
        // The shell verb may have moved or deleted anything.
        self.refresh(cx);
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
            .text_color(rgb(theme::text_soft()))
            .hover(|style| style.bg(rgba(theme::hover())))
            .active(|style| style.opacity(0.8))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.run_context_action(action, window, cx);
            }))
            .child(icons::icon(icon, 14., theme::muted()))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .when_some(shortcut, |item, shortcut| item.child(ui::kbd(shortcut)))
    }

    /// A menu row that opens a flyout panel to its right on hover or click.
    /// The flyout is positioned against the row, so it lines up with it.
    fn context_submenu_parent(
        &mut self,
        kind: ContextSubmenu,
        id: &'static str,
        label: &'static str,
        icon: &'static [u8],
        open: bool,
        items: Vec<Stateful<Div>>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let row = div()
            .id(id)
            .h(px(30.))
            .px_2()
            .rounded(px(theme::RADIUS_SM))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_size(px(theme::FONT_UI))
            .text_color(rgb(theme::text_soft()))
            .when(open, |item| item.bg(rgba(theme::hover())))
            .hover(|style| style.bg(rgba(theme::hover())))
            .active(|style| style.opacity(0.8))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    if let Some(menu) = this.context_menu.as_mut() {
                        if menu.submenu != Some(kind) {
                            menu.submenu = Some(kind);
                            menu.row_hovered = true;
                            menu.flyout_hovered = false;
                            cx.notify();
                        }
                    }
                }
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if let Some(menu) = this.context_menu.as_mut() {
                    menu.submenu = if menu.submenu == Some(kind) {
                        None
                    } else {
                        Some(kind)
                    };
                    cx.notify();
                }
                cx.stop_propagation();
            }))
            .child(icons::icon(icon, 14., theme::muted()))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(icons::icon(icons::CHEVRON_RIGHT, 12., theme::faint()));
        let mut wrap = div()
            .id(format!("{id}-wrap"))
            .relative()
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if !*hovered {
                    if let Some(menu) = this.context_menu.as_mut() {
                        menu.row_hovered = false;
                    }
                    // Give the pointer time to travel into the flyout before
                    // closing it; a still-hovered row or flyout keeps it open.
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(300))
                            .await;
                        this.update(cx, |this, cx| {
                            let Some(menu) = this.context_menu.as_mut() else {
                                return;
                            };
                            if menu.submenu == Some(kind)
                                && !menu.row_hovered
                                && !menu.flyout_hovered
                            {
                                menu.submenu = None;
                                cx.notify();
                            }
                        })
                        .ok();
                    })
                    .detach();
                }
            }))
            .child(row);
        if open {
            let mut submenu = div()
                .id(format!("{id}-submenu"))
                .absolute()
                .left(px(214.))
                .top(px(-4.))
                .w(px(212.))
                .p_1()
                .rounded(px(theme::RADIUS_LG))
                .border_1()
                .border_color(rgba(theme::border_strong()))
                .bg(rgb(theme::popover()))
                .shadow_lg()
                .flex()
                .flex_col()
                .gap_0p5()
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if let Some(menu) = this.context_menu.as_mut() {
                        if *hovered {
                            menu.flyout_hovered = true;
                            cx.notify();
                        } else {
                            menu.flyout_hovered = false;
                            cx.spawn(async move |this, cx| {
                                cx.background_executor()
                                    .timer(Duration::from_millis(300))
                                    .await;
                                this.update(cx, |this, cx| {
                                    let Some(menu) = this.context_menu.as_mut() else {
                                        return;
                                    };
                                    if menu.submenu == Some(kind)
                                        && !menu.row_hovered
                                        && !menu.flyout_hovered
                                    {
                                        menu.submenu = None;
                                        cx.notify();
                                    }
                                })
                                .ok();
                            })
                            .detach();
                        }
                    }
                }));
            for item in items {
                submenu = submenu.child(item);
            }
            wrap = wrap.child(submenu);
        }
        wrap
    }

    /// One row inside a flyout: icon, label, optional hint and its action.
    fn context_flyout_item(
        &mut self,
        id: &'static str,
        label: &'static str,
        icon: &'static [u8],
        hint: Option<&'static str>,
        action: ContextAction,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id((id, action as usize))
            .h(px(30.))
            .px_2()
            .rounded(px(theme::RADIUS_SM))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_size(px(theme::FONT_UI))
            .text_color(rgb(theme::text_soft()))
            .hover(|style| style.bg(rgba(theme::hover())))
            .active(|style| style.opacity(0.8))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.run_context_action(action, window, cx);
            }))
            .child(icons::icon(icon, 14., theme::muted()))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .when_some(hint, |item, hint| {
                item.child(
                    div()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::faint()))
                        .child(hint),
                )
            })
    }

    /// The "Send to" flyout: the same entries Explorer shows, read from the
    /// user's SendTo folder.
    fn context_sendto_parent(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let open = self
            .context_menu
            .as_ref()
            .is_some_and(|menu| menu.submenu == Some(ContextSubmenu::SendTo));
        let mut items = Vec::new();
        if open {
            let targets = dfe_vfs::send_to_targets();
            if targets.is_empty() {
                items.push(
                    div()
                        .id("ctx-sendto-empty")
                        .px_2()
                        .py_1p5()
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::faint()))
                        .child("Nothing in SendTo"),
                );
            }
            for (label, path) in targets {
                items.push(
                    div()
                        .id(format!("ctx-sendto-{label}"))
                        .h(px(30.))
                        .px_2()
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::text_soft()))
                        .hover(|style| style.bg(rgba(theme::hover())))
                        .active(|style| style.opacity(0.8))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.context_menu = None;
                            this.send_selection_to(path.clone(), cx);
                        }))
                        .child(icons::icon(icons::EXTERNAL_LINK, 14., theme::muted()))
                        .child(div().flex_1().min_w_0().truncate().child(label)),
                );
            }
        }
        self.context_submenu_parent(
            ContextSubmenu::SendTo,
            "ctx-sendto",
            "Send to",
            icons::EXTERNAL_LINK,
            open,
            items,
            cx,
        )
    }

    /// Explorer's "Send to": copy the selection into a folder target, or hand
    /// it to the target program.
    fn send_selection_to(&mut self, destination: String, cx: &mut Context<Self>) {
        let selection = self.pane().selection.clone();
        if selection.is_empty() {
            return;
        }
        let path = Path::new(&destination);
        let resolved = if path.is_dir() {
            Some(destination.clone())
        } else {
            dfe_vfs::properties::shortcut_target(path)
        };
        if let Some(folder) = resolved
            .as_deref()
            .filter(|target| Path::new(target).is_dir())
        {
            self.send_copy_to(folder.to_string(), selection, cx);
            return;
        }
        match resolved {
            Some(program) => {
                let _ = std::process::Command::new(program).args(&selection).spawn();
            }
            None => open_path(&destination),
        }
    }

    /// Copy the selection into another folder, with a notice when it ends.
    pub(crate) fn send_copy_to(
        &mut self,
        destination: String,
        sources: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.notice = Some(format!("Sending {} item(s)…", sources.len()));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (done, failed) = cx
                .background_spawn(async move {
                    let progress = dfe_vfs::TransferProgress::default();
                    let mut done = 0usize;
                    let mut failed = 0usize;
                    for source in &sources {
                        let path = Path::new(source);
                        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                            failed += 1;
                            continue;
                        };
                        let target =
                            crate::app::unique_target(Path::new(&destination), name, path.is_dir());
                        match dfe_vfs::copy_tree(path, &target, &progress) {
                            Ok(outcome) if !outcome.cancelled => done += 1,
                            _ => failed += 1,
                        }
                    }
                    (done, failed)
                })
                .await;
            this.update(cx, |this, cx| {
                this.notice = Some(if failed == 0 {
                    format!("Sent {done} item(s)")
                } else {
                    format!("Sent {done}, {failed} failed")
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn context_menu_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(menu) = self.context_menu.clone() else {
            return div().id("context-empty");
        };
        let mut panel = div()
            .id("context-panel")
            .w(px(224.))
            .p_1()
            .rounded(px(theme::RADIUS_LG))
            .border_1()
            .border_color(rgba(theme::border_strong()))
            .bg(rgb(theme::popover()))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap_0p5()
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()));

        if menu.has_target && self.recycle_view() && menu.target.is_none() {
            panel = panel
                .child(self.context_item(
                    "Restore",
                    icons::ROTATE_CW,
                    ContextAction::Restore,
                    Some("enter"),
                    cx,
                ))
                .child(self.context_item(
                    "Delete permanently",
                    icons::TRASH_2,
                    ContextAction::Purge,
                    Some("Del"),
                    cx,
                ))
                .child(menu_divider())
                .child(self.context_item(
                    "Empty Recycle Bin",
                    icons::TRASH_2,
                    ContextAction::EmptyRecycle,
                    None,
                    cx,
                ))
                .child(menu_divider())
                .child(self.context_item(
                    "Properties",
                    icons::INFO,
                    ContextAction::Properties,
                    None,
                    cx,
                ))
                .child(self.context_item(
                    "Refresh",
                    icons::ROTATE_CW,
                    ContextAction::Refresh,
                    Some("F5"),
                    cx,
                ));
        } else if menu.has_target {
            let can_extract = if menu.target.is_some() {
                menu.target
                    .as_deref()
                    .is_some_and(|target| self.can_extract_target(target))
            } else {
                self.can_extract()
            };
            panel = panel
                .child(self.context_item(
                    "Open",
                    icons::EXTERNAL_LINK,
                    ContextAction::Open,
                    Some("enter"),
                    cx,
                ))
                .child(self.context_item(
                    "Open in new tab",
                    icons::PLUS,
                    ContextAction::NewTab,
                    Some("Ctrl T"),
                    cx,
                ))
                .child(self.context_item(
                    "Open containing folder",
                    icons::FOLDER_OPEN,
                    ContextAction::ContainingFolder,
                    None,
                    cx,
                ))
                .child(self.context_item(
                    "Open with\u{2026}",
                    icons::APP_WINDOW,
                    ContextAction::OpenWith,
                    None,
                    cx,
                ))
                .child(self.context_item(
                    "Quick look",
                    icons::EYE,
                    ContextAction::QuickLook,
                    Some("space"),
                    cx,
                ));
            if self.can_play_selected_media() {
                panel = panel.child(self.context_item(
                    "Play in Media Engine",
                    icons::VIDEO,
                    ContextAction::PlayMedia,
                    None,
                    cx,
                ));
            }
            panel = panel
                .child(self.context_item(
                    "Add to Shelf",
                    icons::ARCHIVE,
                    ContextAction::AddToShelf,
                    Some("Ctrl Shift A"),
                    cx,
                ))
                .child(self.context_item(
                    "Send to device\u{2026}",
                    icons::EXTERNAL_LINK,
                    ContextAction::SendToDevice,
                    None,
                    cx,
                ));
            if !self.pane().selection.is_empty() {
                panel = panel.child(self.context_sendto_parent(cx));
            }
            if menu.target.is_none() {
                panel = panel.child(self.tag_row(cx));
            }
            if can_extract {
                panel = panel.child(self.context_item(
                    "Extract here",
                    icons::FOLDER_OPEN,
                    ContextAction::Extract,
                    None,
                    cx,
                ));
            }
            if self.can_add_to_archive() {
                let items = vec![
                    self.context_flyout_item(
                        "ctx-archive",
                        "Add to ZIP",
                        icons::ARCHIVE,
                        Some(".zip"),
                        ContextAction::AddToZip,
                        cx,
                    ),
                    self.context_flyout_item(
                        "ctx-archive",
                        "Add to 7z",
                        icons::ARCHIVE,
                        Some(".7z"),
                        ContextAction::AddTo7z,
                        cx,
                    ),
                    self.context_flyout_item(
                        "ctx-archive",
                        "Add to tar.zst",
                        icons::ARCHIVE,
                        Some(".tar.zst"),
                        ContextAction::AddToTarZst,
                        cx,
                    ),
                    self.context_flyout_item(
                        "ctx-archive",
                        "Add to RAR",
                        icons::ARCHIVE,
                        Some(if dfe_vfs::can_create_rar() {
                            ".rar"
                        } else {
                            "needs WinRAR"
                        }),
                        ContextAction::AddToRar,
                        cx,
                    ),
                ];
                panel = panel
                    .child(menu_divider())
                    .child(self.context_submenu_parent(
                        ContextSubmenu::Archive,
                        "ctx-archive",
                        "Add to archive",
                        icons::ARCHIVE,
                        menu.submenu == Some(ContextSubmenu::Archive),
                        items,
                        cx,
                    ));
            }
            if menu.target.is_none() && self.has_convertible_selection() {
                panel = panel.child(self.context_item(
                    "Convert\u{2026}",
                    icons::ROTATE_CW,
                    ContextAction::Convert,
                    None,
                    cx,
                ));
            }
            panel = panel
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
                    "Properties",
                    icons::INFO,
                    ContextAction::Properties,
                    None,
                    cx,
                ))
                .child(self.context_item(
                    "Reveal in new tab",
                    icons::FOLDER_SEARCH,
                    ContextAction::Reveal,
                    None,
                    cx,
                ))
                .child(menu_divider())
                .child(self.context_item(
                    "Show more options\u{2026}",
                    icons::COMMAND,
                    ContextAction::ShellMenu,
                    Some("Shift F10"),
                    cx,
                ));
        } else if self.recycle_view() {
            panel = panel
                .child(self.context_item(
                    "Empty Recycle Bin",
                    icons::TRASH_2,
                    ContextAction::EmptyRecycle,
                    None,
                    cx,
                ))
                .child(self.context_item(
                    "Refresh",
                    icons::ROTATE_CW,
                    ContextAction::Refresh,
                    Some("F5"),
                    cx,
                ));
        } else {
            let new_items = vec![
                self.context_flyout_item(
                    "ctx-new",
                    "New folder",
                    icons::PLUS,
                    Some("Ctrl Shift N"),
                    ContextAction::NewFolder,
                    cx,
                ),
                self.context_flyout_item(
                    "ctx-new",
                    "New text file",
                    icons::FILE_TEXT,
                    None,
                    ContextAction::NewFile,
                    cx,
                ),
                self.context_flyout_item(
                    "ctx-new",
                    "New Markdown note",
                    icons::BOOK_OPEN,
                    None,
                    ContextAction::NewMarkdown,
                    cx,
                ),
                self.context_flyout_item(
                    "ctx-new",
                    "New JSON file",
                    icons::BRACES,
                    None,
                    ContextAction::NewJson,
                    cx,
                ),
                self.context_flyout_item(
                    "ctx-new",
                    "New bitmap image",
                    icons::IMAGE,
                    None,
                    ContextAction::NewBitmap,
                    cx,
                ),
            ];
            panel = panel
                .child(self.context_submenu_parent(
                    ContextSubmenu::New,
                    "ctx-new",
                    "New",
                    icons::PLUS,
                    menu.submenu == Some(ContextSubmenu::New),
                    new_items,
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
            if dfe_vfs::is_inside_archive(&self.current_path()) {
                panel = panel.child(menu_divider()).child(self.context_item(
                    "Extract here",
                    icons::FOLDER_OPEN,
                    ContextAction::Extract,
                    None,
                    cx,
                ));
            }
            if !dfe_vfs::is_archive_path(&self.current_path())
                && !dfe_vfs::is_remote_path(&self.current_path())
                && !self.recycle_view()
            {
                panel = panel.child(menu_divider()).child(self.context_item(
                    "Organize this folder\u{2026}",
                    icons::LIST,
                    ContextAction::Organize,
                    None,
                    cx,
                ));
            }
            if dfe_vfs::is_drive_root(&self.current_path()) {
                panel = panel
                    .child(menu_divider())
                    .child(self.context_item(
                        "Analyze this drive",
                        icons::HARD_DRIVE,
                        ContextAction::DiskAnalyzer,
                        None,
                        cx,
                    ))
                    .child(self.context_item(
                        "Storage overview",
                        icons::DATABASE,
                        ContextAction::Storage,
                        None,
                        cx,
                    ))
                    .child(self.context_item(
                        "Junk Cleaner",
                        icons::TRASH_2,
                        ContextAction::JunkCleaner,
                        None,
                        cx,
                    ));
            }
        }

        div()
            .id("context-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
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
            .child(
                anchored()
                    .position(point(px(menu.x), px(menu.y)))
                    .snap_to_window()
                    .child(panel),
            )
    }
}

pub(crate) fn open_with(path: &str) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("rundll32")
            .arg("shell32.dll,OpenAs_RunDLL")
            .arg(path)
            .spawn();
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
