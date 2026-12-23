//! Disk-usage modal backed by the recursive VFS scan.

use std::path::Path;
use std::sync::Arc;

use dfe_vfs::{ScanNode, ScanResult};
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, div, prelude::*, px, relative, rgb, rgba,
};

use crate::app::{ExplorerApp, group_label, same_path};
use crate::icons;
use crate::state::format_bytes;
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn open_disk_usage(&mut self, cx: &mut Context<Self>) {
        self.scan_open = true;
        self.start_scan(cx);
    }

    pub(crate) fn start_scan(&mut self, cx: &mut Context<Self>) {
        let path = self.current_path();
        // A new folder means the analyzer's filter, drill-down and page start over.
        self.tree_page = 0;
        self.analyzer_ext_filter = None;
        self.analyzer_ext_files.clear();
        self.treemap_root = None;
        self.treemap_focus = None;
        self.spawn_scan(path, false, cx);
    }

    /// Drop this folder's cached trees and read it again.
    pub(crate) fn rescan(&mut self, cx: &mut Context<Self>) {
        let path = self.current_path();
        // Targeted: only this folder's cache goes, other folders stay warm.
        self.scan_cache.retain(|key, _| !same_path(key, &path));
        self.cancel_scan();
        self.spawn_scan(path, true, cx);
    }

    /// Stop the running scan. Bumping the generation makes a task that is
    /// already in flight drop its result instead of overwriting newer state.
    pub(crate) fn cancel_scan(&mut self) {
        self.scan_task = None;
        self.scan_running = false;
        self.scanning_path = None;
        self.scan_progress = None;
        self.scan_progress_view = None;
        self.scan_generation = self.scan_generation.wrapping_add(1);
    }

    fn spawn_scan(&mut self, path: String, force: bool, cx: &mut Context<Self>) {
        // Single flight: one scan per path at a time. A forced Rescan ignores
        // a stale scanning_path, because cancel_scan already cleared it.
        if !force
            && self
                .scanning_path
                .as_deref()
                .is_some_and(|scanning| same_path(scanning, &path))
        {
            return;
        }
        if force {
            // A forced read must not be answered by any stored disk copy.
            self.scan_cache.retain(|key, _| !same_path(key, &path));
            dfe_vfs::folder_cache::discard(&path);
            dfe_vfs::cache::discard(&path);
        }
        // Serve an in-memory tree for this folder before spawning anything.
        let cached = self
            .scan_cache
            .iter()
            .find(|(key, _)| same_path(key, &path))
            .map(|(_, scan)| scan.clone());
        let have_scan = match cached {
            Some(scan) => {
                self.scan = Some(scan);
                self.scan_running = false;
                self.refresh_analyzer_changes(&path);
                true
            }
            None => self
                .scan
                .as_ref()
                .is_some_and(|scan| same_path(&scan.root.path, &path)),
        };
        self.scanning_path = Some(path.clone());
        let progress = Arc::new(dfe_vfs::ScanProgress::default());
        let progress_scan = progress.clone();
        self.scan_progress = Some(progress);
        self.scan_progress_view = None;
        if !have_scan {
            self.scan_running = true;
        }
        self.scan_generation = self.scan_generation.wrapping_add(1);
        let generation = self.scan_generation;
        self.scan_task = Some(cx.spawn(async move |this, cx| {
            // Show the stored tree at once. It is the difference between an
            // instant page and a spinner while a million files are walked.
            let mut shown_cached = false;
            let mut stored_mft = false;
            if !force {
                let key = path.clone();
                let stored = cx
                    .background_spawn(async move {
                        dfe_vfs::folder_cache::load(&key)
                            .or_else(|| dfe_vfs::cache::load_any(&key))
                            .or_else(|| dfe_vfs::cache::scan_from_drive_index(&key))
                    })
                    .await;
                if let Some(stored) = stored {
                    stored_mft = stored.source_mft;
                    let key = path.clone();
                    shown_cached = this
                        .update(cx, |this, cx| {
                            if this.scan_generation != generation
                                || !same_path(&this.current_path(), &key)
                            {
                                return false;
                            }
                            this.scan = Some(Arc::new(stored));
                            this.scan_running = false;
                            this.refresh_analyzer_changes(&key);
                            cx.notify();
                            true
                        })
                        .unwrap_or(false);
                }
            }
            // A newer scan or a cancel owns the state now; leave it alone.
            if this
                .update(cx, |this, _| this.scan_generation != generation)
                .unwrap_or(true)
            {
                return;
            }
            // A drive index younger than ten minutes is good enough. An older
            // `$MFT` index also stays when the process is not elevated: a walk
            // is slower and skips protected folders, so a silent refresh would
            // make the answer worse, not newer. Rescan still forces one.
            let keep_index =
                dfe_vfs::cache::is_fresh(&path) || (stored_mft && !dfe_vfs::is_elevated());
            if shown_cached && dfe_vfs::is_drive_root(&path) && keep_index {
                this.update(cx, |this, cx| {
                    if this.scan_generation == generation
                        && this
                            .scanning_path
                            .as_deref()
                            .is_some_and(|scanning| same_path(scanning, &path))
                    {
                        this.scanning_path = None;
                        this.scan_progress = None;
                        this.scan_progress_view = None;
                    }
                    cx.notify();
                })
                .ok();
                return;
            }
            let target = path.clone();
            let cache_key = target.clone();
            let visible_key = target.clone();
            let (result, snapshot) = cx
                .background_spawn(async move {
                    let result = dfe_vfs::scan_fresh(&target, Some(progress_scan));
                    dfe_vfs::folder_cache::store(&target, &result);
                    let snapshot = dfe_vfs::snapshot::load(&target);
                    (result, snapshot)
                })
                .await;
            this.update(cx, |this, cx| {
                if this.scan_cache.len() >= 2 {
                    // Bounded cache: evict an arbitrary other entry.
                    if let Some(oldest) = this
                        .scan_cache
                        .keys()
                        .find(|key| *key != &cache_key)
                        .cloned()
                    {
                        this.scan_cache.remove(&oldest);
                    }
                }
                let result = Arc::new(result);
                this.scan_cache.insert(cache_key, result.clone());
                if this.scan_generation != generation {
                    // Cancelled or replaced: keep the tree in the cache for
                    // next time, but do not touch what the user sees now.
                    cx.notify();
                    return;
                }
                // Never replace another folder's view with this one's result.
                if same_path(&this.current_path(), &visible_key) {
                    this.scan = Some(result);
                    this.snapshot = snapshot;
                    this.refresh_analyzer_changes(&visible_key);
                    this.scan_running = false;
                }
                if this
                    .scanning_path
                    .as_deref()
                    .is_some_and(|scanning| same_path(scanning, &visible_key))
                {
                    this.scanning_path = None;
                    this.scan_progress = None;
                    this.scan_progress_view = None;
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(crate) fn close_disk_usage(&mut self, cx: &mut Context<Self>) {
        self.scan_open = false;
        self.cancel_scan();
        cx.notify();
    }

    pub(crate) fn disk_usage_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let path = self.current_path();
        let scanning = self
            .scanning_path
            .as_deref()
            .is_some_and(|scanning| same_path(scanning, &path));
        let scan = self
            .scan
            .as_ref()
            .filter(|scan| same_path(&scan.root.path, &path));
        let body: AnyElement = if let Some(scan) = scan {
            disk_usage_body(scan, cx)
        } else if scanning {
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .child(icons::icon(icons::HARD_DRIVE, 34., theme::accent_soft()))
                .child(
                    div()
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::muted()))
                        .child("Scanning folder…"),
                )
                .child(
                    div()
                        .max_w(px(420.))
                        .truncate()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::faint()))
                        .child(path.clone()),
                )
                .into_any_element()
        } else {
            div().size_full().into_any_element()
        };

        div()
            .id("disk-usage-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme::scrim()))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_disk_usage(cx)))
            .child(
                div()
                    .id("disk-usage-panel")
                    .w(px(760.))
                    .h(px(560.))
                    .max_h(relative(0.86))
                    .rounded(px(theme::RADIUS_XL))
                    .border_1()
                    .border_color(rgba(theme::border_strong()))
                    .bg(rgb(theme::popover()))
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
                            .border_color(rgba(theme::border_soft()))
                            .child(
                                div()
                                    .size(px(30.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgba(theme::accent_wash()))
                                    .child(icons::icon(
                                        icons::HARD_DRIVE,
                                        16.,
                                        theme::accent_soft(),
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
                                            .text_color(rgb(theme::text()))
                                            .child("Disk usage"),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(theme::FONT_TINY))
                                            .text_color(rgb(theme::faint()))
                                            .child(path),
                                    ),
                            )
                            .child(
                                ui::pill_button("disk-rescan", "Rescan", icons::ROTATE_CW)
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.rescan(cx);
                                    })),
                            )
                            .child(ui::icon_button("disk-close", icons::X, false).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.close_disk_usage(cx);
                                }),
                            )),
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
                            .border_color(rgba(theme::border_soft()))
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::faint()))
                            .child(ui::kbd("esc"))
                            .child("close")
                            .child(div().flex_1())
                            .child("Recursive scan · local disk"),
                    ),
            )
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
        theme::accent(),
        theme::amber(),
        theme::violet(),
        theme::emerald(),
        theme::cyan(),
        theme::pink(),
        theme::orange(),
        theme::slate(),
    ];
    let total = scan.total.max(1);
    let mut segments: Vec<(&str, u64, u32)> = scan
        .root
        .children
        .iter()
        .take(8)
        .enumerate()
        .map(|(index, child)| {
            (
                child.name.as_str(),
                child.size,
                palette[index % palette.len()],
            )
        })
        .collect();
    let covered: u64 = segments.iter().map(|(_, size, _)| *size).sum();
    if covered < scan.total {
        segments.push(("Other", scan.total - covered, theme::faint()));
    }

    div()
        .id("disk-usage-scroll")
        .size_full()
        .overflow_y_scroll()
        .scrollbar_width(px(8.))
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
                        .text_color(rgb(theme::text()))
                        .child(format_bytes(scan.total)),
                )
                .child(
                    div()
                        .pb_1()
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::faint()))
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
                    .text_color(rgb(theme::amber()))
                    .child("Scan hit the entry limit; sizes below that point are partial."),
            )
        })
        .when(scan.errors > 0, |body| {
            body.child(
                div()
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::rose()))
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
                        .bg(rgba(theme::track()))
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
                                        .text_color(rgb(theme::text_soft()))
                                        .child((*name).to_string()),
                                )
                                .child(
                                    div()
                                        .font_features(ui::tnum())
                                        .text_size(px(theme::FONT_TINY))
                                        .text_color(rgb(theme::faint()))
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
                        .hover(|style| style.bg(rgba(theme::hover())))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_disk_usage(cx);
                            if is_dir {
                                this.navigate(path.clone(), cx);
                            } else {
                                let parent = Path::new(&path)
                                    .parent()
                                    .map(|parent| parent.to_string_lossy().to_string())
                                    .unwrap_or_else(|| path.clone());
                                this.navigate(parent, cx);
                                this.pane_mut().selection = vec![path.clone()];
                                this.pane_mut().anchor = None;
                            }
                            cx.notify();
                        }))
                        .child(icons::icon(
                            if item.is_dir {
                                icons::FOLDER
                            } else {
                                icons::FILE
                            },
                            14.,
                            if item.is_dir {
                                theme::amber()
                            } else {
                                theme::slate()
                            },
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
                                        .text_color(rgb(theme::text_soft()))
                                        .child(item.name.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::FONT_TINY))
                                        .text_color(rgb(theme::faint()))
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
                                        .text_color(rgb(theme::muted()))
                                        .child(format_bytes(item.size)),
                                )
                                .child(
                                    div()
                                        .h(px(3.))
                                        .w_full()
                                        .rounded_full()
                                        .bg(rgba(theme::track()))
                                        .child(
                                            div()
                                                .h_full()
                                                .rounded_full()
                                                .bg(rgb(theme::accent()))
                                                .w(relative(ratio)),
                                        ),
                                ),
                        )
                })),
        )
        .into_any_element()
}
