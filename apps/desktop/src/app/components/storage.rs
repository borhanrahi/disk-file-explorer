//! Storage page: drive overview, space categories, junk cleanup, large files
//! and duplicate detection.

use dfe_vfs::{DuplicateGroup, ScanResult};
use gpui::{
    ClickEvent, Context, Div, FontWeight, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, div, prelude::*, px, relative, rgb, rgba,
};

use crate::app::{AppPage, ExplorerApp};
use crate::icons;
use crate::state::format_bytes;
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn open_storage(&mut self, cx: &mut Context<Self>) {
        self.set_page(AppPage::Storage, cx);
        self.start_scan(cx);
        self.start_junk_scan(cx);
    }

    pub(crate) fn start_junk_scan(&mut self, cx: &mut Context<Self>) {
        let locations = self.junk_locations.clone();
        self.junk_scanning = true;
        self.junk_task = Some(cx.spawn(async move |this, cx| {
            let stats = cx
                .background_spawn(async move { dfe_vfs::junk_sizes(&locations) })
                .await;
            this.update(cx, |this, cx| {
                this.junk_stats = stats;
                if this.junk_selected.is_empty() {
                    let recommended: std::collections::HashSet<String> = this
                        .junk_stats
                        .iter()
                        .filter(|(_, path, _)| {
                            this.junk_locations
                                .iter()
                                .find(|location| &location.path == path)
                                .map(|location| dfe_vfs::junk_is_safe(&location.id))
                                .unwrap_or(false)
                        })
                        .map(|(_, path, _)| path.clone())
                        .collect();
                    this.junk_selected = recommended;
                }
                this.junk_scanning = false;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(crate) fn clean_selected_junk(&mut self, cx: &mut Context<Self>) {
        let selected: Vec<_> = self
            .junk_locations
            .iter()
            .filter(|location| self.junk_selected.contains(&location.path))
            .cloned()
            .collect();
        if selected.is_empty() {
            return;
        }
        self.junk_selected.clear();
        self.junk_task = Some(cx.spawn(async move |this, cx| {
            let freed = cx
                .background_spawn(async move { dfe_vfs::clean_junk(&selected) })
                .await;
            this.update(cx, |this, cx| {
                this.notice = Some(format!("Freed {}", format_bytes(freed)));
                this.scan_cache.clear();
                this.start_junk_scan(cx);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn delete_duplicate_copies(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let count = paths.len();
        self.duplicate_task = Some(cx.spawn(async move |this, cx| {
            let deleted = cx
                .background_spawn(async move {
                    let mut deleted = 0usize;
                    for path in paths {
                        if trash::delete(&path).is_ok() {
                            deleted += 1;
                        }
                    }
                    deleted
                })
                .await;
            this.update(cx, |this, cx| {
                this.notice = Some(format!(
                    "Moved {deleted} of {count} duplicate(s) to the Recycle Bin"
                ));
                this.duplicates = None;
                this.scan_cache.clear();
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn start_duplicate_scan(&mut self, cx: &mut Context<Self>) {
        let Some(scan) = self.scan.clone() else {
            return;
        };
        self.duplicates_scanning = true;
        self.duplicate_task = Some(cx.spawn(async move |this, cx| {
            let groups = cx
                .background_spawn(async move { dfe_vfs::find_duplicates(&scan.root) })
                .await;
            this.update(cx, |this, cx| {
                this.duplicates = Some(groups);
                this.duplicates_scanning = false;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(crate) fn storage_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let path = self.current_path();
        let scan = self.scan.clone();
        let mut page = div()
            .id("storage-page")
            .size_full()
            .overflow_y_scroll()
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            .child(self.storage_header(&path, cx))
            .child(self.drive_cards(cx));

        page = if self.scan_running {
            page.child(scanning_note(&path))
        } else if let Some(scan) = scan.as_ref() {
            page.child(self.category_card(scan))
        } else {
            page.child(empty_note(cx))
        };

        page = page.child(self.storage_suggestions(cx));
        page = page.child(
            div()
                .flex()
                .gap_3()
                .items_start()
                .child(div().flex_1().min_w_0().child(self.junk_card(cx)))
                .child(div().w(px(320.)).flex_none().child(self.duplicates_card(cx))),
        );

        if let Some(scan) = scan.as_ref() {
            page = page.child(
                div()
                    .flex()
                    .gap_3()
                    .items_start()
                    .child(div().flex_1().min_w_0().child(large_files_card(scan, cx)))
                    .child(div().w(px(320.)).flex_none().child(self.empty_folders_card(scan, cx))),
            );
            page = page.child(old_files_card(scan, cx));
        }
        page
    }

    fn empty_folders_card(&mut self, scan: &ScanResult, cx: &mut Context<Self>) -> Div {
        let folders = dfe_vfs::find_empty_folders(&scan.root);
        let count = folders.len();
        let to_remove = folders.clone();
        let mut card = div()
            .rounded(px(theme::RADIUS_LG))
            .bg(rgb(theme::PANEL))
            .p_3()
            .flex()
            .flex_col()
            .gap_1()
            .child(ui::section_label("EMPTY FOLDERS"));
        if count == 0 {
            card = card.child(
                div()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::FAINT))
                    .child("No empty folders."),
            );
        } else {
            card = card
                .child(
                    div()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::FAINT))
                        .child(format!("{count} folders hold nothing")),
                )
                .children(folders.iter().take(5).map(|folder| {
                    div()
                        .truncate()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::MUTED))
                        .child(folder.clone())
                }))
                .child(
                    div().pt_1().child(
                        ui::pill_button("empty-remove", "Remove", icons::TRASH_2).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.remove_empty_folders_now(to_remove.clone(), cx);
                            }),
                        ),
                    ),
                );
        }
        card
    }

    fn remove_empty_folders_now(&mut self, folders: Vec<String>, cx: &mut Context<Self>) {
        if folders.is_empty() {
            return;
        }
        let count = folders.len();
        self.junk_task = Some(cx.spawn(async move |this, cx| {
            let removed = cx
                .background_spawn(async move { dfe_vfs::remove_empty_folders(&folders) })
                .await;
            this.update(cx, |this, cx| {
                this.notice = Some(format!("Removed {removed} of {count} empty folder(s)"));
                this.scan_cache.clear();
                this.rescan(cx);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn storage_header(&mut self, path: &str, cx: &mut Context<Self>) -> Div {
        div()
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
                    .child(
                        div()
                            .font_family(theme::DISPLAY_FONT)
                            .text_size(px(theme::FONT_DISPLAY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT))
                            .child("Storage"),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(theme::FONT_META))
                            .text_color(rgb(theme::MUTED))
                            .child(format!("Clean up and reclaim space \u{b7} {path}")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.drive_selector(cx))
                    .child(
                        ui::pill_button("storage-rescan", "Rescan", icons::ROTATE_CW).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.rescan(cx)),
                        ),
                    ),
            )
    }

    fn drive_cards(&mut self, cx: &mut Context<Self>) -> Div {
        div().flex().flex_wrap().gap_3().children(
            self.drives
                .clone()
                .into_iter()
                .enumerate()
                .map(|(index, drive)| {
                    let mount = drive.mount_point.clone();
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
                    div()
                        .id(("storage-drive", index))
                        .w(px(250.))
                        .rounded(px(theme::RADIUS_LG))
                        .bg(rgb(theme::PANEL))
                        .p_3()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgba(theme::HOVER)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.navigate(mount.clone(), cx);
                            this.set_page(AppPage::Explorer, cx);
                        }))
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
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(theme::TEXT))
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::FONT_TINY))
                                        .text_color(rgb(theme::FAINT))
                                        .child(format!("{:.0}%", percent * 100.)),
                                ),
                        )
                        .child(
                            div().h(px(6.)).w_full().rounded_full().bg(rgba(theme::TRACK)).child(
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
                                .child(format!(
                                    "{} free of {}",
                                    format_bytes(drive.free_bytes),
                                    format_bytes(drive.total_bytes)
                                )),
                        )
                }),
        )
    }

    fn category_card(&mut self, scan: &ScanResult) -> Div {
        let categories = categorize(scan);
        let total = scan.total.max(1) as f32;
        let mut card = div()
            .rounded(px(theme::RADIUS_LG))
            .bg(rgb(theme::PANEL))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(ui::section_label("SPACE BREAKDOWN"))
                    .child(
                        div()
                            .font_features(ui::tnum())
                            .text_size(px(theme::FONT_META))
                            .text_color(rgb(theme::MUTED))
                            .child(format_bytes(scan.total)),
                    ),
            )
            .child(
                div()
                    .h(px(10.))
                    .w_full()
                    .rounded_full()
                    .overflow_hidden()
                    .bg(rgba(theme::TRACK))
                    .flex()
                    .children(categories.iter().map(|(_, size, color)| {
                        div()
                            .h_full()
                            .bg(rgb(*color))
                            .w(relative(*size as f32 / total))
                    })),
            );
        for (label, size, color) in categories {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().size(px(8.)).rounded_full().bg(rgb(color)))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::TEXT_SOFT))
                            .child(label),
                    )
                    .child(
                        div()
                            .font_features(ui::tnum())
                            .text_size(px(theme::FONT_META))
                            .text_color(rgb(theme::MUTED))
                            .child(format_bytes(size)),
                    ),
            );
        }
        card
    }

    fn junk_card(&mut self, cx: &mut Context<Self>) -> Div {
        let total: u64 = self.junk_stats.iter().map(|(_, _, size)| *size).sum();
        let selected_total: u64 = self
            .junk_stats
            .iter()
            .filter(|(_, path, _)| self.junk_selected.contains(path))
            .map(|(_, _, size)| *size)
            .sum();
        let all_selected = !self.junk_stats.is_empty()
            && self
                .junk_stats
                .iter()
                .all(|(_, path, _)| self.junk_selected.contains(path));

        let mut card = div()
            .rounded(px(theme::RADIUS_LG))
            .bg(rgb(theme::PANEL))
            .p_3()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(ui::section_label("CLEANUP RECOMMENDATIONS"))
                    .child(div().flex_1())
                    .child(
                        div()
                            .font_features(ui::tnum())
                            .text_size(px(theme::FONT_META))
                            .text_color(rgb(theme::MUTED))
                            .child(if self.junk_scanning {
                                "Scanning\u{2026}".to_string()
                            } else {
                                format!("{} detected", format_bytes(total))
                            }),
                    ),
            );
        if self.junk_stats.is_empty() && !self.junk_scanning {
            card = card.child(
                div()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::FAINT))
                    .child("Nothing to clean right now."),
            );
        }

        let groups = [
            ("app", "Application items"),
            ("system", "System items"),
            ("browser", "Browser caches"),
            ("dev", "Developer caches"),
        ];
        for (group_index, (kind, title)) in groups.iter().enumerate() {
            let rows: Vec<(String, String, u64)> = self
                .junk_stats
                .clone()
                .into_iter()
                .filter(|(_, path, _)| {
                    self.junk_locations
                        .iter()
                        .find(|location| &location.path == path)
                        .map(|location| location.kind == *kind)
                        .unwrap_or(false)
                })
                .collect();
            if rows.is_empty() {
                continue;
            }
            let group_total: u64 = rows.iter().map(|(_, _, size)| *size).sum();
            card = card.child(
                div()
                    .pt_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(theme::FONT_TINY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::FAINT))
                    .child(title.to_string())
                    .child(div().flex_1())
                    .child(format_bytes(group_total)),
            );
            for (row_index, (label, path, size)) in rows.into_iter().enumerate() {
                let checked = self.junk_selected.contains(&path);
                let toggle_path = path.clone();
                let open_path = path.clone();
                card = card.child(
                    div()
                        .id(("junk-row", group_index * 100 + row_index))
                        .h(px(34.))
                        .px_2()
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgba(theme::HOVER)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if !this.junk_selected.remove(&toggle_path) {
                                this.junk_selected.insert(toggle_path.clone());
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .size(px(16.))
                                .flex_none()
                                .rounded(px(4.))
                                .border_1()
                                .border_color(if checked {
                                    rgba(theme::accent_alpha(0x66))
                                } else {
                                    rgba(theme::BORDER_STRONG)
                                })
                                .bg(if checked {
                                    rgb(theme::ACCENT)
                                } else {
                                    rgba(0x00000000)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(checked, |box_| {
                                    box_.child(icons::icon(icons::CHECK, 10., theme::ON_ACCENT))
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(px(theme::FONT_UI))
                                        .text_color(rgb(theme::TEXT_SOFT))
                                        .child(label),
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
                            div()
                                .font_features(ui::tnum())
                                .text_size(px(theme::FONT_META))
                                .text_color(rgb(theme::MUTED))
                                .child(format_bytes(size)),
                        )
                        .child(
                            div()
                                .id(("junk-open", group_index * 100 + row_index))
                                .size(px(22.))
                                .rounded(px(theme::RADIUS_XS))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|style| style.bg(rgba(theme::HOVER_STRONG)))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.navigate(open_path.clone(), cx);
                                    this.set_page(AppPage::Explorer, cx);
                                }))
                                .child(icons::icon(icons::FOLDER_OPEN, 13., theme::MUTED)),
                        ),
                );
            }
        }

        card.child(
            div()
                .pt_2()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .id("junk-select-all")
                        .cursor_pointer()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::ACCENT_SOFT))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if all_selected {
                                this.junk_selected.clear();
                            } else {
                                this.junk_selected = this
                                    .junk_stats
                                    .iter()
                                    .map(|(_, path, _)| path.clone())
                                    .collect();
                            }
                            cx.notify();
                        }))
                        .child(if all_selected {
                            "Clear selection"
                        } else {
                            "Select all"
                        }),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .font_features(ui::tnum())
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::MUTED))
                        .child(format!("{} selected", format_bytes(selected_total))),
                )
                .child(
                    ui::pill_button("junk-clean", "Proceed", icons::TRASH_2)
                        .when(selected_total == 0, |button| button.opacity(0.5))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if !this.junk_selected.is_empty() {
                                this.clean_selected_junk(cx);
                            }
                        })),
                ),
        )
    }

    fn storage_suggestions(&mut self, cx: &mut Context<Self>) -> Div {
        let largest = self
            .scan
            .as_ref()
            .and_then(|scan| scan.largest_files.first().cloned());
        let largest_detail = match &largest {
            Some(file) => format!("{} \u{b7} {}", file.name, format_bytes(file.size)),
            None => "Scan a folder to find the biggest files".to_string(),
        };
        let largest_parent = largest.as_ref().map(|file| {
            std::path::Path::new(&file.path)
                .parent()
                .map(|parent| parent.to_string_lossy().to_string())
                .unwrap_or_else(|| file.path.clone())
        });
        let downloads = self
            .locations
            .iter()
            .find(|location| location.id == "downloads")
            .map(|location| location.path.clone());
        let downloads_detail = downloads
            .clone()
            .unwrap_or_else(|| "No Downloads folder".to_string());
        let duplicates_detail = match &self.duplicates {
            Some(groups) if !groups.is_empty() => {
                format!("{} groups found \u{b7} ready to clean", groups.len())
            }
            Some(_) => "No duplicates found".to_string(),
            None => "Not scanned yet".to_string(),
        };
        div()
            .flex()
            .flex_wrap()
            .gap_3()
            .child(suggestion_card(
                "Clean large files",
                largest_detail,
                "Open",
                icons::FILE_TEXT,
                theme::ACCENT,
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(parent) = largest_parent.clone() {
                        this.navigate(parent, cx);
                        this.set_page(AppPage::Explorer, cx);
                    }
                }),
            ))
            .child(suggestion_card(
                "Manage downloaded files",
                downloads_detail,
                "Open",
                icons::DOWNLOAD,
                theme::AMBER,
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(path) = downloads.clone() {
                        this.navigate(path, cx);
                        this.set_page(AppPage::Explorer, cx);
                    }
                }),
            ))
            .child(suggestion_card(
                "Delete duplicate files",
                duplicates_detail,
                "Find",
                icons::COPY,
                theme::VIOLET,
                cx.listener(|this, _: &ClickEvent, _, cx| this.start_duplicate_scan(cx)),
            ))
    }

    fn duplicates_card(&mut self, cx: &mut Context<Self>) -> Div {
        let duplicates = self.duplicates.clone();
        let mut card = div()
            .rounded(px(theme::RADIUS_LG))
            .bg(rgb(theme::PANEL))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(ui::section_label("DUPLICATES"))
                    .child(div().flex_1())
                    .child(
                        ui::pill_button(
                            "dupes-scan",
                            if self.duplicates_scanning { "Hashing\u{2026}" } else { "Find" },
                            icons::SEARCH,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.start_duplicate_scan(cx)
                        })),
                    ),
            );
        let note = |text: &str| {
            div()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::FAINT))
                .child(text.to_string())
        };
        match duplicates {
            None => card = card.child(note("Finds identical files in the scanned folder.")),
            Some(groups) if groups.is_empty() => {
                card = card.child(note("No duplicates found."));
            }
            Some(groups) => {
                let wasted: u64 = groups
                    .iter()
                    .map(|group| group.size.saturating_mul(group.paths.len() as u64 - 1))
                    .sum();
                card = card.child(
                    div()
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::MUTED))
                        .child(format!(
                            "{} groups \u{b7} {} wasted",
                            groups.len(),
                            format_bytes(wasted)
                        )),
                );
                for (index, group) in groups.iter().take(6).enumerate() {
                    card = card.child(duplicate_row(index, group, cx));
                }
            }
        }
        card
    }
}

fn duplicate_row(
    index: usize,
    group: &DuplicateGroup,
    cx: &mut Context<ExplorerApp>,
) -> Stateful<Div> {
    let copies = group.paths[1..].to_vec();
    let copy_count = copies.len();
    div()
        .id(("dupe-group", index))
        .py_1()
        .flex()
        .flex_col()
        .gap_0p5()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .font_features(ui::tnum())
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::TEXT_SOFT))
                        .child(format_bytes(group.size)),
                )
                .child(
                    div()
                        .px_1()
                        .rounded(px(theme::RADIUS_XS))
                        .bg(rgba(theme::ACCENT_WASH))
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::ACCENT_SOFT))
                        .child(format!("\u{d7} {}", group.paths.len())),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .id(("dupe-delete", index))
                        .px_2()
                        .h(px(24.))
                        .rounded(px(theme::RADIUS_XS))
                        .flex()
                        .items_center()
                        .gap_1()
                        .cursor_pointer()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::ROSE))
                        .hover(|style| style.bg(rgba(theme::HOVER)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.delete_duplicate_copies(copies.clone(), cx);
                        }))
                        .child(icons::icon(icons::TRASH_2, 11., theme::ROSE))
                        .child(format!("delete {copy_count} copy")),
                ),
        )
        .child(
            div()
                .truncate()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::FAINT))
                .child(group.paths[0].clone()),
        )
}

fn suggestion_card(
    title: &'static str,
    detail: String,
    action: &'static str,
    icon: &'static [u8],
    color: u32,
    on_click: impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Div {
    div()
        .flex_1()
        .min_w(px(240.))
        .rounded(px(theme::RADIUS_LG))
        .bg(rgb(theme::PANEL))
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .size(px(30.))
                .rounded(px(theme::RADIUS_SM))
                .bg(rgba(theme::ACCENT_WASH))
                .flex()
                .items_center()
                .justify_center()
                .child(icons::icon(icon, 15., color)),
        )
        .child(
            div()
                .text_size(px(theme::FONT_TITLE))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::TEXT))
                .child(title),
        )
        .child(
            div()
                .flex_1()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::FAINT))
                .child(detail),
        )
        .child(
            ui::pill_button(title, action, icons::CHEVRON_RIGHT).on_click(on_click),
        )
}

fn large_files_card(scan: &ScanResult, cx: &mut Context<ExplorerApp>) -> Div {
    let max = scan
        .largest_files
        .first()
        .map(|file| file.size)
        .unwrap_or(1)
        .max(1);
    let mut card = div()
        .rounded(px(theme::RADIUS_LG))
        .bg(rgb(theme::PANEL))
        .p_3()
        .flex()
        .flex_col()
        .gap_1()
        .child(ui::section_label("LARGE FILES"));
    if scan.largest_files.is_empty() {
        card = card.child(
            div()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::FAINT))
                .child("No files scanned."),
        );
    }
    for (index, file) in scan.largest_files.iter().take(8).enumerate() {
        let path = file.path.clone();
        card = card.child(
            div()
                .id(("storage-large", index))
                .h(px(32.))
                .px_2()
                .rounded(px(theme::RADIUS_SM))
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .hover(|style| style.bg(rgba(theme::HOVER)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let parent = std::path::Path::new(&path)
                        .parent()
                        .map(|parent| parent.to_string_lossy().to_string())
                        .unwrap_or_else(|| path.clone());
                    this.navigate(parent, cx);
                    this.selection = vec![path.clone()];
                    this.anchor = None;
                    this.set_page(AppPage::Explorer, cx);
                }))
                .child(icons::icon(icons::FILE, 13., theme::SLATE))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::TEXT_SOFT))
                        .child(file.path.clone()),
                )
                .child(
                    div()
                        .w(px(120.))
                        .h(px(4.))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(rgba(theme::TRACK))
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(rgb(theme::ACCENT))
                                .w(relative(file.size as f32 / max as f32)),
                        ),
                )
                .child(
                    div()
                        .w(px(80.))
                        .text_right()
                        .font_features(ui::tnum())
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::MUTED))
                        .child(format_bytes(file.size)),
                ),
        );
    }
    card
}

fn old_files_card(scan: &ScanResult, cx: &mut Context<ExplorerApp>) -> Div {
    let mut card = div()
        .rounded(px(theme::RADIUS_LG))
        .bg(rgb(theme::PANEL))
        .p_3()
        .flex()
        .flex_col()
        .gap_1()
        .child(ui::section_label("OLD FILES"));
    if scan.oldest_files.is_empty() {
        card = card.child(
            div()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::FAINT))
                .child("No files scanned."),
        );
    }
    for (index, file) in scan.oldest_files.iter().take(8).enumerate() {
        let path = file.path.clone();
        card = card.child(
            div()
                .id(("storage-old", index))
                .h(px(32.))
                .px_2()
                .rounded(px(theme::RADIUS_SM))
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .hover(|style| style.bg(rgba(theme::HOVER)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let parent = std::path::Path::new(&path)
                        .parent()
                        .map(|parent| parent.to_string_lossy().to_string())
                        .unwrap_or_else(|| path.clone());
                    this.navigate(parent, cx);
                    this.selection = vec![path.clone()];
                    this.anchor = None;
                    this.set_page(AppPage::Explorer, cx);
                }))
                .child(icons::icon(icons::FILE, 13., theme::SLATE))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::TEXT_SOFT))
                        .child(file.path.clone()),
                )
                .child(
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(rgba(theme::BORDER_SOFT))
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::MUTED))
                        .child(dfe_vfs::snapshot::format_age(file.modified)),
                )
                .child(
                    div()
                        .w(px(80.))
                        .text_right()
                        .font_features(ui::tnum())
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::MUTED))
                        .child(format_bytes(file.size)),
                ),
        );
    }
    card
}

fn categorize(scan: &ScanResult) -> Vec<(&'static str, u64, u32)> {
    let mut user = 0u64;
    let mut system = 0u64;
    let mut recycle = 0u64;
    let mut other = 0u64;
    for child in &scan.root.children {
        let size = child.size;
        match child.name.to_ascii_lowercase().as_str() {
            "$recycle.bin" => recycle = recycle.saturating_add(size),
            "users" => user = user.saturating_add(size),
            "windows" | "program files" | "program files (x86)" | "programdata"
            | "system volume information" => system = system.saturating_add(size),
            _ => other = other.saturating_add(size),
        }
    }
    vec![
        ("User files", user, theme::ACCENT),
        ("System & apps", system, theme::VIOLET),
        ("Recycle bin", recycle, theme::EMERALD),
        ("Other", other, theme::SLATE),
    ]
}

fn scanning_note(path: &str) -> Div {
    div()
        .h(px(120.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .child(
            div()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::MUTED))
                .child("Reading the folder tree\u{2026}"),
        )
        .child(
            div()
                .max_w(px(420.))
                .truncate()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::FAINT))
                .child(path.to_string()),
        )
}

fn empty_note(cx: &mut Context<ExplorerApp>) -> Div {
    div()
        .h(px(120.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .child(
            div()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::FAINT))
                .child("Nothing scanned yet"),
        )
        .child(
            ui::pill_button("storage-empty-scan", "Scan", icons::ROTATE_CW).on_click(
                cx.listener(|this, _: &ClickEvent, _, cx| this.start_scan(cx)),
            ),
        )
}
