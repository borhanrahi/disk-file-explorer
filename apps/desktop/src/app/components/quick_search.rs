//! Quick search: one floating panel over apps, files, folders, bookmarks,
//! Windows settings pages and arithmetic.
//!
//! The name indexes are loaded or built in the background, one per drive, and
//! every query is matched off the UI thread with a generation token so a slow
//! answer for an old query can never replace the current one.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use dfe_core::DriveKind;
use dfe_core::nameindex::{SearchKind, eval_expression, ranked_score};
use dfe_vfs::nameindex::{IndexProgress, NameIndex, load_or_build};
use gpui::{
    ClickEvent, Context, ParentElement, Stateful, StatefulInteractiveElement, Styled, div,
    prelude::*, px, rgb, rgba,
};

use crate::app::{AppPage, ExplorerApp, open_path};
use crate::icons;
use crate::{theme, ui};

/// Rows of name matches per page.
const PAGE_SIZE: usize = 50;

pub(crate) struct QuickSearchState {
    pub(crate) query: String,
    pub(crate) results: Vec<QuickResult>,
    pub(crate) active: usize,
    /// Bumped on every query; a finished search only lands when it still matches.
    pub(crate) token: u64,
    pub(crate) searching: bool,
    /// Every name that matched the last query, before the display cap.
    pub(crate) matches: usize,
    /// Which page of matches is shown, from 0.
    pub(crate) page: usize,
}

#[derive(Clone)]
pub(crate) struct QuickResult {
    pub(crate) kind: SearchKind,
    pub(crate) label: String,
    pub(crate) detail: String,
    /// Path, URI or executable the row opens.
    pub(crate) target: String,
    pub(crate) is_dir: bool,
}

/// Everything the background search needs besides the indexes.
struct SearchSnapshot {
    apps: Vec<(String, String)>,
    bookmarks: Vec<(String, String)>,
    settings: Vec<(String, String)>,
    recents: Vec<String>,
    picks: HashMap<String, u64>,
}

impl ExplorerApp {
    pub(crate) fn quick_search_open(&self) -> bool {
        self.quick_search.is_some()
    }

    pub(crate) fn open_quick_search(&mut self, cx: &mut Context<Self>) {
        if self.quick_search.is_some() {
            self.close_quick_search(cx);
            return;
        }
        self.quick_search = Some(QuickSearchState {
            query: String::new(),
            results: Vec::new(),
            active: 0,
            token: 0,
            searching: false,
            matches: 0,
            page: 0,
        });
        self.ensure_apps(cx);
        self.ensure_search_indexes(cx);
        self.quick_search_changed(cx);
        cx.notify();
    }

    pub(crate) fn close_quick_search(&mut self, cx: &mut Context<Self>) {
        self.quick_search = None;
        // The per-drive name indexes are big; reload them from disk next time.
        self.search_indexes.clear();
        self.search_tasks.clear();
        cx.notify();
    }

    /// Load the stored index for every drive, building the missing ones on
    /// worker threads. A finished drive re-runs the current query.
    fn ensure_search_indexes(&mut self, cx: &mut Context<Self>) {
        let roots: Vec<String> = self
            .drives
            .iter()
            .filter(|drive| !matches!(drive.kind, DriveKind::Network | DriveKind::Optical))
            .map(|drive| drive.mount_point.clone())
            .filter(|mount| !mount.is_empty())
            .collect();
        for root in roots {
            if self.search_indexes.contains_key(&root) || self.search_building.contains(&root) {
                continue;
            }
            self.search_building.insert(root.clone());
            let progress = Arc::new(IndexProgress::default());
            progress.set_phase(format!("{} starting", root.trim_end_matches('\\')));
            self.search_progress.insert(root.clone(), progress.clone());
            let build_root = root.clone();
            let task = cx.spawn(async move |this, cx| {
                let inner_root = build_root.clone();
                let built = cx
                    .background_spawn(async move { load_or_build(&inner_root, &progress) })
                    .await;
                this.update(cx, |this, cx| {
                    this.search_building.remove(&build_root);
                    this.search_progress.remove(&build_root);
                    // A closed panel must not keep the drive index alive.
                    if this.quick_search.is_some() {
                        this.search_indexes
                            .insert(build_root.clone(), Arc::new(built));
                        this.quick_search_changed(cx);
                    }
                    cx.notify();
                })
                .ok();
            });
            self.search_tasks.push(task);
        }
    }

    /// Re-run the query off the UI thread.
    fn quick_search_changed(&mut self, cx: &mut Context<Self>) {
        let Some(state) = &mut self.quick_search else {
            return;
        };
        state.token = state.token.wrapping_add(1);
        let token = state.token;
        let page = state.page;
        let query = state.query.clone();
        state.searching = true;
        let indexes: Vec<(String, Arc<NameIndex>)> = self
            .search_indexes
            .iter()
            .map(|(root, index)| (root.clone(), index.clone()))
            .collect();
        let snapshot = SearchSnapshot {
            apps: self
                .apps
                .iter()
                .map(|app| (app.name.clone(), app_open_target(app)))
                .collect(),
            bookmarks: self.search_bookmarks(),
            settings: windows_settings(),
            recents: self.settings.search_recents.clone(),
            picks: self.settings.search_picks.clone().into_iter().collect(),
        };
        self.search_task = Some(cx.spawn(async move |this, cx| {
            let (results, matches) = cx
                .background_spawn(async move { compute_results(&indexes, &query, &snapshot, page) })
                .await;
            this.update(cx, |this, cx| {
                if let Some(state) = &mut this.quick_search {
                    if state.token == token {
                        state.results = results;
                        state.matches = matches;
                        if matches > 0 {
                            let last_page = matches.saturating_sub(1) / PAGE_SIZE;
                            state.page = state.page.min(last_page);
                        }
                        state.active = 0;
                        state.searching = false;
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Move one page through the name matches.
    fn quick_search_page(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(state) = &mut self.quick_search else {
            return;
        };
        let pages = state.matches.div_ceil(PAGE_SIZE).max(1) as isize;
        let next = (state.page as isize + delta).clamp(0, pages - 1) as usize;
        if next == state.page {
            return;
        }
        state.page = next;
        self.quick_search_changed(cx);
        cx.notify();
    }

    /// Paths the quick search offers as bookmarks: quick access, drives,
    /// saved servers and the Shelf.
    fn search_bookmarks(&self) -> Vec<(String, String)> {
        let mut items = Vec::new();
        for location in &self.locations {
            items.push((location.label.clone(), location.path.clone()));
        }
        for drive in &self.drives {
            let label = match &drive.label {
                Some(label) => format!("{} · {label}", drive.name),
                None => format!("{} drive", drive.name),
            };
            items.push((label, drive.mount_point.clone()));
        }
        for remote in &self.settings.remotes {
            items.push((remote.label.clone(), remote.url.clone()));
        }
        for shelf in &self.settings.shelf {
            let label = Path::new(shelf)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| shelf.clone());
            items.push((label, shelf.clone()));
        }
        items
    }

    fn note_search_open(&mut self, target: &str) {
        self.settings.search_recents.retain(|item| item != target);
        self.settings.search_recents.insert(0, target.to_string());
        self.settings.search_recents.truncate(50);
        *self
            .settings
            .search_picks
            .entry(target.to_string())
            .or_insert(0) += 1;
        dfe_vfs::settings::save(&self.settings);
    }

    /// Run the active row, or the one under a click.
    pub(crate) fn quick_search_activate(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(result) = self
            .quick_search
            .as_ref()
            .and_then(|state| state.results.get(index))
            .cloned()
        else {
            return;
        };
        self.note_search_open(&result.target);
        match result.kind {
            SearchKind::Calculator => {
                self.copy_path(result.label.clone(), cx);
            }
            SearchKind::Setting => open_path(&result.target),
            SearchKind::App => open_path(&result.target),
            SearchKind::Bookmark => {
                self.set_page(AppPage::Explorer, cx);
                self.navigate(result.target.clone(), cx);
            }
            SearchKind::Folder => {
                self.set_page(AppPage::Explorer, cx);
                self.navigate(result.target.clone(), cx);
            }
            SearchKind::File => {
                if result.is_dir {
                    self.set_page(AppPage::Explorer, cx);
                    self.navigate(result.target.clone(), cx);
                } else {
                    open_path(&result.target);
                }
            }
        }
        self.quick_search = None;
        cx.notify();
    }

    /// Open the active result in a new tab on its folder, with the item selected.
    fn quick_search_reveal(&mut self, cx: &mut Context<Self>) {
        let Some(result) = self
            .quick_search
            .as_ref()
            .and_then(|state| state.results.get(state.active))
            .cloned()
        else {
            return;
        };
        self.quick_search = None;
        if matches!(
            result.kind,
            SearchKind::File | SearchKind::Folder | SearchKind::Bookmark
        ) && !result.target.starts_with("ms-settings:")
        {
            self.reveal_in_new_tab(result.target, cx);
        }
        cx.notify();
    }

    /// Keyboard routing while the panel is open. Returns true when handled.
    pub(crate) fn quick_search_key(
        &mut self,
        key: &str,
        typed: Option<&str>,
        mod_key: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.quick_search.is_none() {
            return false;
        }
        match key {
            "escape" => {
                self.close_quick_search(cx);
                return true;
            }
            "space" if mod_key => {
                self.close_quick_search(cx);
                return true;
            }
            "up" => {
                if let Some(state) = &mut self.quick_search {
                    state.active = state.active.saturating_sub(1);
                }
                cx.notify();
                return true;
            }
            "down" => {
                if let Some(state) = &mut self.quick_search {
                    let last = state.results.len().saturating_sub(1);
                    state.active = (state.active + 1).min(last);
                }
                cx.notify();
                return true;
            }
            "enter" if mod_key => {
                self.quick_search_reveal(cx);
                return true;
            }
            "enter" => {
                let active = self
                    .quick_search
                    .as_ref()
                    .map(|state| state.active)
                    .unwrap_or(0);
                self.quick_search_activate(active, cx);
                return true;
            }
            "backspace" => {
                if let Some(state) = &mut self.quick_search {
                    state.query.pop();
                    state.page = 0;
                }
                self.quick_search_changed(cx);
                cx.notify();
                return true;
            }
            "pagedown" => {
                self.quick_search_page(1, cx);
                return true;
            }
            "pageup" => {
                self.quick_search_page(-1, cx);
                return true;
            }
            _ => {}
        }
        if !mod_key {
            if let Some(typed) = typed {
                if let Some(state) = &mut self.quick_search {
                    state.query.push_str(typed);
                    state.page = 0;
                }
                self.quick_search_changed(cx);
                cx.notify();
                return true;
            }
        }
        true
    }

    pub(crate) fn quick_search_panel(&mut self, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let Some(state) = &self.quick_search else {
            return div().id("quick-empty");
        };
        let query = state.query.clone();
        let results = state.results.clone();
        let active = state.active;
        let searching = state.searching;
        let matches = state.matches;
        let page = state.page;
        let pages = matches.div_ceil(PAGE_SIZE).max(1);

        let mut rows = Vec::new();
        for (index, result) in results.iter().enumerate() {
            let is_active = index == active;
            let kind = result.kind;
            let icon = match kind {
                SearchKind::Calculator => icons::BRACES,
                SearchKind::App => icons::APP_WINDOW,
                SearchKind::File => icons::FILE_TEXT,
                SearchKind::Folder => icons::FOLDER,
                SearchKind::Bookmark => icons::PIN,
                SearchKind::Setting => icons::MONITOR,
            };
            rows.push(
                div()
                    .id(("quick-row", index))
                    .h(px(38.))
                    .mx_1()
                    .px_2()
                    .rounded(px(theme::RADIUS_SM))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .when(is_active, |row| row.bg(rgba(theme::selected())))
                    .when(!is_active, |row| {
                        row.hover(|style| style.bg(rgba(theme::hover())))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.quick_search_activate(index, cx);
                    }))
                    .child(icons::icon(icon, 14., theme::accent()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(theme::FONT_UI))
                                    .text_color(rgb(theme::text()))
                                    .child(result.label.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(theme::FONT_TINY))
                                    .text_color(rgb(theme::faint()))
                                    .child(result.detail.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::faint()))
                            .child(kind.label()),
                    )
                    .into_any_element(),
            );
        }

        let mut status = String::new();
        for progress in self.search_progress.values() {
            status = format!("{} · {} names", progress.phase(), progress.count());
        }
        if status.is_empty() {
            let total: usize = self.search_indexes.values().map(|index| index.len()).sum();
            status = if total > 0 {
                format!("{total} names indexed")
            } else {
                "No name index yet".to_string()
            };
        }
        if searching {
            status.push_str(" · searching…");
        } else if matches > 0 {
            status.push_str(&format!(
                " · {matches} name match{}",
                if matches == 1 { "" } else { "es" }
            ));
        }

        let hint = if query.is_empty() {
            "Type to search files, folders, apps, bookmarks, settings - or arithmetic like 12*3+1"
        } else if results.is_empty() && !searching {
            "No matches"
        } else {
            ""
        };

        div()
            .id("quick-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .flex()
            .justify_center()
            .items_start()
            .pt(px((self.window_height * 0.12).max(40.)))
            .bg(rgba(theme::scrim()))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_quick_search(cx);
            }))
            .child(
                div()
                    .id("quick-panel")
                    .w(px((self.window_width - 48.).min(680.)))
                    .rounded(px(theme::RADIUS_XL))
                    .border_1()
                    .border_color(rgba(theme::border_strong()))
                    .bg(rgb(theme::popover()))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                    .child(
                        div()
                            .h(px(52.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .border_b_1()
                            .border_color(rgba(theme::border_soft()))
                            .child(icons::icon(icons::SEARCH, 16., theme::accent()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_size(px(theme::FONT_BODY))
                                    .text_color(rgb(theme::text()))
                                    .child(if query.is_empty() {
                                        div()
                                            .text_color(rgb(theme::faint()))
                                            .child("Search everything…")
                                            .into_any_element()
                                    } else {
                                        div().truncate().child(query.clone()).into_any_element()
                                    })
                                    .child(div().w(px(1.)).h(px(16.)).bg(rgb(theme::accent()))),
                            )
                            .child(ui::kbd("alt space"))
                            .child(
                                div()
                                    .id("quick-close")
                                    .size(px(24.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgba(theme::hover_strong())))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.close_quick_search(cx);
                                    }))
                                    .child(icons::icon(icons::X, 12., theme::muted())),
                            ),
                    )
                    .child(
                        div()
                            .id("quick-results")
                            .max_h(px((self.window_height - 260.).max(180.)))
                            .overflow_y_scroll()
                            .scrollbar_width(px(8.))
                            .py_1()
                            .flex()
                            .flex_col()
                            .when(!hint.is_empty(), |list| {
                                list.child(
                                    div()
                                        .px_3()
                                        .py_4()
                                        .text_size(px(theme::FONT_UI))
                                        .text_color(rgb(theme::faint()))
                                        .child(hint.to_string()),
                                )
                            })
                            .children(rows),
                    )
                    .child(
                        div()
                            .h(px(30.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .border_t_1()
                            .border_color(rgba(theme::border_soft()))
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::faint()))
                            .child(status)
                            .child(div().flex_1())
                            .when(pages > 1, |footer| {
                                footer
                                    .child(
                                        div()
                                            .id("quick-prev")
                                            .px_1()
                                            .rounded(px(theme::RADIUS_XS))
                                            .cursor_pointer()
                                            .hover(|style| style.bg(rgba(theme::hover())))
                                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                this.quick_search_page(-1, cx);
                                            }))
                                            .child("\u{2039}"),
                                    )
                                    .child(format!("{} / {}", page + 1, pages))
                                    .child(
                                        div()
                                            .id("quick-next")
                                            .px_1()
                                            .rounded(px(theme::RADIUS_XS))
                                            .cursor_pointer()
                                            .hover(|style| style.bg(rgba(theme::hover())))
                                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                this.quick_search_page(1, cx);
                                            }))
                                            .child("\u{203a}"),
                                    )
                            })
                            .child(ui::kbd("enter"))
                            .child("open")
                            .child(ui::kbd("ctrl enter"))
                            .child("reveal")
                            .child(ui::kbd("esc"))
                            .child("close"),
                    ),
            )
    }
}

/// The best of every source for one query: calculator, apps, bookmarks,
/// settings, then file and folder names from each drive index.
fn compute_results(
    indexes: &[(String, Arc<NameIndex>)],
    query: &str,
    snapshot: &SearchSnapshot,
    page: usize,
) -> (Vec<QuickResult>, usize) {
    let query = query.trim();
    if query.is_empty() {
        return (Vec::new(), 0);
    }
    let mut results: Vec<(i32, QuickResult)> = Vec::new();

    if let Some(answer) = eval_expression(query) {
        results.push((
            10_000,
            QuickResult {
                kind: SearchKind::Calculator,
                label: answer,
                detail: format!("{query} - click to copy"),
                target: query.to_string(),
                is_dir: false,
            },
        ));
    }

    let recency = |target: &str| snapshot.recents.iter().position(|item| item == target);
    let picks = |target: &str| snapshot.picks.get(target).copied().unwrap_or(0);

    for (label, target) in &snapshot.apps {
        if let Some(score) = ranked_score(label, query, picks(target), recency(target)) {
            results.push((
                score + 40,
                QuickResult {
                    kind: SearchKind::App,
                    label: label.clone(),
                    detail: "Application".to_string(),
                    target: target.clone(),
                    is_dir: false,
                },
            ));
        }
    }
    for (label, target) in &snapshot.bookmarks {
        if let Some(score) = ranked_score(label, query, picks(target), recency(target)) {
            results.push((
                score + 20,
                QuickResult {
                    kind: SearchKind::Bookmark,
                    label: label.clone(),
                    detail: target.clone(),
                    target: target.clone(),
                    is_dir: true,
                },
            ));
        }
    }
    for (label, target) in &snapshot.settings {
        if let Some(score) = ranked_score(label, query, picks(target), recency(target)) {
            results.push((
                score + 10,
                QuickResult {
                    kind: SearchKind::Setting,
                    label: label.clone(),
                    detail: "Windows Settings".to_string(),
                    target: target.clone(),
                    is_dir: false,
                },
            ));
        }
    }

    let mut file_hits: Vec<(i32, QuickResult)> = Vec::new();
    let mut matches = 0usize;
    let offset = page.saturating_mul(PAGE_SIZE);
    let fetch = offset.saturating_add(PAGE_SIZE);
    for (_root, index) in indexes {
        let (hits, total) = index.search_page(query, 0, fetch);
        matches += total;
        for (position, hit) in hits.into_iter().enumerate() {
            let base = 90 - (position.min(60) as i32);
            let boost = (picks(&hit.path).min(20) as i32) * 8
                + recency(&hit.path)
                    .map(|position| 20 - (position.min(20) as i32))
                    .unwrap_or(0);
            let detail = Path::new(&hit.path)
                .parent()
                .map(|parent| parent.to_string_lossy().to_string())
                .unwrap_or_default();
            let label = Path::new(&hit.path)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| hit.path.clone());
            file_hits.push((
                base + boost,
                QuickResult {
                    kind: if hit.is_dir {
                        SearchKind::Folder
                    } else {
                        SearchKind::File
                    },
                    label,
                    detail,
                    target: hit.path,
                    is_dir: hit.is_dir,
                },
            ));
        }
    }
    file_hits.sort_by(|a, b| b.0.cmp(&a.0));
    let mut seen = std::collections::HashSet::new();
    let page_hits: Vec<QuickResult> = file_hits
        .into_iter()
        .filter(|(_, hit)| seen.insert(hit.target.to_lowercase()))
        .skip(offset)
        .take(PAGE_SIZE)
        .map(|(_, hit)| hit)
        .collect();

    // The calculator, apps, bookmarks and settings head the first page only.
    let mut final_results: Vec<QuickResult> = Vec::new();
    if page == 0 {
        results.sort_by(|a, b| b.0.cmp(&a.0));
        final_results.extend(results.into_iter().map(|(_, result)| result));
    }
    final_results.extend(page_hits);
    (final_results, matches)
}

/// Where opening an installed app goes: its executable from the icon path,
/// else its install folder, else its id.
fn app_open_target(app: &dfe_core::InstalledApp) -> String {
    if let Some(icon) = &app.display_icon {
        let candidate = icon
            .trim()
            .trim_matches('"')
            .split(',')
            .next()
            .unwrap_or("")
            .trim_matches('"');
        if candidate.to_lowercase().ends_with(".exe") && Path::new(candidate).exists() {
            return candidate.to_string();
        }
    }
    if let Some(location) = &app.install_location {
        if Path::new(location).exists() {
            return location.clone();
        }
    }
    app.id.clone()
}

#[cfg(target_os = "windows")]
fn windows_settings() -> Vec<(String, String)> {
    const SETTINGS: [(&str, &str); 18] = [
        ("Display", "ms-settings:display"),
        ("Sound", "ms-settings:sound"),
        ("Notifications", "ms-settings:notifications"),
        ("Power & battery", "ms-settings:powersleep"),
        ("Storage", "ms-settings:storagesense"),
        ("Apps & features", "ms-settings:appsfeatures"),
        ("Default apps", "ms-settings:defaultapps"),
        ("Startup apps", "ms-settings:startupapps"),
        ("Bluetooth & devices", "ms-settings:bluetooth"),
        ("Wi-Fi", "ms-settings:network-wifi"),
        ("Network & internet", "ms-settings:network"),
        ("Windows Update", "ms-settings:windowsupdate"),
        ("Privacy", "ms-settings:privacy"),
        ("Date & time", "ms-settings:dateandtime"),
        ("Mouse", "ms-settings:mousetouchpad"),
        ("Keyboard", "ms-settings:keyboard"),
        ("Developer", "ms-settings:developers"),
        ("About", "ms-settings:about"),
    ];
    SETTINGS
        .iter()
        .map(|(label, uri)| (label.to_string(), uri.to_string()))
        .collect()
}

#[cfg(not(target_os = "windows"))]
fn windows_settings() -> Vec<(String, String)> {
    Vec::new()
}
