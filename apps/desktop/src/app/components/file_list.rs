//! The five folder views (Details, List, Grid, Columns, Photos), grouping
//! headings, the card grids and their empty states.

use std::collections::HashMap;
use std::sync::Arc;

use dfe_core::{EntryInfo, EntryKind};
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent,
    ObjectFit, ParentElement, RenderImage, Stateful, StatefulInteractiveElement, Styled, div, img,
    prelude::*, px, rgb, rgba, uniform_list,
};

use crate::app::{ContextMenuState, ExplorerApp};
use crate::icons;
use crate::state::{Column, Row, SortKey, ViewMode, format_bytes, format_date};
use crate::{theme, ui};

/// Box the card previews are decoded into; the photos wall is 220 wide.
const THUMBNAIL_SIDE: u32 = 256;
/// How many decoded previews the grid keeps before it stops caching.
const THUMBNAIL_CACHE: usize = 512;

impl ExplorerApp {
    pub(crate) fn file_header(&mut self, cx: &mut Context<Self>) -> Div {
        // A narrow pane keeps the name and size columns and drops the rest
        // rather than clipping them at the pane edge.
        let columns = self.shown_columns();
        let mut header = div()
            .h(px(theme::HEADER_H))
            .flex_none()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap_2p5()
            .px(px(if self.tight_pane() { 8. } else { 16. }))
            .border_b_1()
            .border_color(rgba(theme::border_soft()))
            .text_size(px(theme::FONT_LABEL))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme::faint()))
            .child(div().w(px(26.)).flex_none())
            .child(self.sort_header("NAME", SortKey::Name, None, true, cx));
        for column in columns {
            header = header.child(self.sort_header(
                column.label(),
                column.sort_key(),
                Some(column.width()),
                false,
                cx,
            ));
        }
        header
    }

    /// The Details columns that fit the pane right now.
    fn shown_columns(&self) -> Vec<Column> {
        let columns = self.pane().detail_columns.clone();
        if self.tight_pane() {
            columns
                .into_iter()
                .filter(|column| *column == Column::Size)
                .collect()
        } else {
            columns
        }
    }

    pub(crate) fn sort_header(
        &mut self,
        label: &'static str,
        key: SortKey,
        width: Option<f32>,
        grow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.pane().sort_key == key;
        let asc = self.pane().sort_dir > 0;
        let arrow = if active {
            if asc {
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
            .hover(|style| style.text_color(rgb(theme::muted())))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.toggle_sort(key);
                cx.notify();
            }))
            .child(label)
            .child(icons::icon(
                arrow,
                10.,
                if active {
                    theme::text_soft()
                } else {
                    theme::faint()
                },
            ))
    }

    pub(crate) fn file_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let drop_weak = cx.weak_entity();
        let mut pane = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .on_drop::<gpui::ExternalPaths>(move |paths, _window, cx| {
                let dropped: Vec<String> = paths
                    .paths()
                    .iter()
                    .map(|path| path.to_string_lossy().to_string())
                    .collect();
                let _ = drop_weak.update(cx, |this, cx| {
                    let destination = this.current_path();
                    this.send_copy_to(destination, dropped, cx);
                });
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.context_menu = Some(ContextMenuState::new(
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                        false,
                        None,
                    ));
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

        let view = self.pane().view;
        let tags: HashMap<String, String> = self
            .pane()
            .visible
            .iter()
            .filter_map(|entry| {
                self.settings
                    .tag_for(&entry.path)
                    .map(|tag| (entry.path.clone(), tag.to_string()))
            })
            .collect();

        match view {
            ViewMode::Details => {
                pane = pane.child(self.file_header(cx));
                pane = pane.child(self.rows_list(tags, true, cx));
            }
            ViewMode::List => {
                pane = pane.child(self.rows_list(tags, false, cx));
            }
            ViewMode::Grid => {
                pane = pane.child(self.card_grid(tags, 176., 136., false, cx));
            }
            ViewMode::Photos => {
                pane = pane.child(self.card_grid(tags, 220., 190., true, cx));
            }
            ViewMode::Columns => {
                pane = pane.child(self.columns_view(cx));
            }
        }
        pane
    }

    /// Virtualized rows for Details and List, including group headings.
    fn rows_list(
        &mut self,
        tags: HashMap<String, String>,
        details: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let entries = self.pane().visible.clone();
        if entries.is_empty() {
            return self.empty_list_state(cx);
        }
        let full_meta = !self.tight_pane();
        let columns = self.shown_columns();
        let rows = self.pane().rows.clone();
        let selection = self.pane().selection.clone();
        let weak = cx.weak_entity();
        let list = uniform_list("file-rows", rows.len(), move |range, _window, _cx| {
            range
                .map(|row_index| match &rows[row_index] {
                    Row::Group { label, count } => group_row(label, *count, row_index),
                    Row::Entry { index } => {
                        let entry = entries[*index].clone();
                        let is_selected = selection.iter().any(|path| path == &entry.path);
                        let tag = tags.get(&entry.path).cloned();
                        let weak = weak.clone();
                        let menu_weak = weak.clone();
                        let drag_weak = weak.clone();
                        let clicked_path = entry.path.clone();
                        let opened = entry.clone();
                        let index = *index;
                        file_row(
                            &entry,
                            row_index,
                            is_selected,
                            details,
                            full_meta,
                            &columns,
                            tag,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            move |event: &MouseDownEvent, _window, cx| {
                                let position =
                                    (f32::from(event.position.x), f32::from(event.position.y));
                                weak.update(cx, |this, cx| {
                                    this.select_click(index, clicked_path.clone(), event.modifiers);
                                    this.drag_origin = Some(position);
                                    if event.click_count == 2 {
                                        this.open_entry(opened.clone(), cx);
                                    }
                                    cx.notify();
                                })
                                .ok();
                            },
                        )
                        .on_mouse_move(move |event: &MouseMoveEvent, window, cx| {
                            let paths = drag_weak
                                .update(cx, |this, cx| {
                                    let Some((x, y)) = this.drag_origin else {
                                        return None;
                                    };
                                    if event.pressed_button != Some(MouseButton::Left) {
                                        this.drag_origin = None;
                                        return None;
                                    }
                                    let dx = f32::from(event.position.x) - x;
                                    let dy = f32::from(event.position.y) - y;
                                    // A few pixels of slack keeps plain clicks clicks.
                                    if dx * dx + dy * dy < 36. {
                                        return None;
                                    }
                                    this.drag_origin = None;
                                    cx.notify();
                                    Some(this.pane().selection.clone())
                                })
                                .ok()
                                .flatten();
                            if let Some(paths) = paths.filter(|paths| !paths.is_empty()) {
                                if let Some(hwnd) =
                                    crate::app::components::media::window_hwnd(window)
                                {
                                    dfe_vfs::shell::start_file_drag(hwnd, &paths);
                                }
                            }
                        })
                        .on_mouse_down(
                            MouseButton::Right,
                            move |event: &MouseDownEvent, _window, cx| {
                                let x = f32::from(event.position.x);
                                let y = f32::from(event.position.y);
                                menu_weak
                                    .update(cx, |this, cx| {
                                        this.select_only(index);
                                        this.context_menu =
                                            Some(ContextMenuState::new(x, y, true, None));
                                        cx.notify();
                                    })
                                    .ok();
                                cx.stop_propagation();
                            },
                        )
                    }
                })
                .collect::<Vec<_>>()
        })
        .track_scroll(&self.pane().scroll)
        .flex_1()
        .min_h_0();
        div().flex_1().min_h_0().flex().child(list)
    }

    /// Card layouts: the plain Grid and the bigger Photos wall.
    fn card_grid(
        &mut self,
        tags: HashMap<String, String>,
        tile_w: f32,
        tile_h: f32,
        photos: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let entries = self.pane().visible.clone();
        if entries.is_empty() {
            return self.empty_list_state(cx);
        }
        let selection = self.pane().selection.clone();
        let weak = cx.weak_entity();
        let mut grid = div()
            .id("grid-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scrollbar_width(px(8.))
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
            let is_image = !is_dir
                && matches!(
                    entry.extension.as_deref(),
                    Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "bmp" | "ico")
                );
            let tag = tags.get(&entry.path).cloned();
            let (folder_bg, ink) = if is_dir {
                let pastels = [
                    (theme::folder_amber(), theme::on_folder_amber()),
                    (theme::folder_periwinkle(), theme::on_folder_periwinkle()),
                    (theme::folder_rose(), theme::on_folder_rose()),
                    (theme::folder_mint(), theme::on_folder_mint()),
                ];
                let slot = entry.name.bytes().map(usize::from).sum::<usize>() % pastels.len();
                pastels[slot]
            } else {
                (0, color)
            };
            let meta = if entry.kind == EntryKind::Directory {
                "Folder".to_string()
            } else {
                match &entry.extension {
                    Some(ext) => format!("{} · {}", ext.to_uppercase(), format_bytes(entry.size)),
                    None => format_bytes(entry.size),
                }
            };
            let thumb = if is_image {
                self.thumbnails.get(&entry.path).cloned()
            } else {
                None
            };
            if is_image && thumb.is_none() {
                self.request_thumbnail(entry.path.clone(), cx);
            }
            let preview = if let Some(image) = thumb.clone() {
                img(image)
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element()
            } else {
                icons::icon(ui::entry_icon(&entry), 30., ink).into_any_element()
            };
            let card = div()
                .id(("tile", index))
                .w(px(tile_w))
                .h(px(tile_h))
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
                    tile.bg(rgba(theme::selected()))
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
                .on_mouse_down(
                    MouseButton::Left,
                    move |event: &MouseDownEvent, _window, cx| {
                        weak.update(cx, |this, cx| {
                            this.select_click(index, path.clone(), event.modifiers);
                            if event.click_count == 2 {
                                this.open_entry(opened.clone(), cx);
                            }
                            cx.notify();
                        })
                        .ok();
                    },
                )
                .on_mouse_down(
                    MouseButton::Right,
                    move |event: &MouseDownEvent, _window, cx| {
                        let x = f32::from(event.position.x);
                        let y = f32::from(event.position.y);
                        menu_weak
                            .update(cx, |this, cx| {
                                this.select_only(index);
                                this.context_menu = Some(ContextMenuState::new(x, y, true, None));
                                cx.notify();
                            })
                            .ok();
                        cx.stop_propagation();
                    },
                );

            let card = if photos {
                card.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .rounded(px(theme::RADIUS_MD))
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgba((ink << 8) | 0x18))
                        .when(is_dir, |thumb| thumb.bg(rgba((ink << 8) | 0x2c)))
                        .child(preview),
                )
            } else {
                card.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .size(px(40.))
                                .rounded(px(if is_image { theme::RADIUS_SM } else { 999. }))
                                .overflow_hidden()
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(rgba((ink << 8) | 0x24))
                                .when(is_image, |tile| {
                                    tile.child(match thumb.clone() {
                                        Some(image) => img(image)
                                            .size_full()
                                            .object_fit(ObjectFit::Cover)
                                            .into_any_element(),
                                        None => icons::icon(ui::entry_icon(&entry), 18., ink)
                                            .into_any_element(),
                                    })
                                })
                                .when(!is_image, |tile| {
                                    tile.child(icons::icon(ui::entry_icon(&entry), 18., ink))
                                }),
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
                                    if is_dir { ink } else { theme::faint() },
                                )),
                        ),
                )
            };

            let card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .when_some(tag.clone(), |name, tag| {
                                name.child(
                                    div()
                                        .size(px(7.))
                                        .rounded_full()
                                        .flex_none()
                                        .bg(rgb(ui::tag_color(&tag))),
                                )
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(theme::FONT_BODY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if is_dir { rgb(ink) } else { rgb(theme::text()) })
                                    .child(entry.name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(theme::FONT_TINY))
                            .text_color(if is_dir {
                                rgb(ink)
                            } else {
                                rgb(theme::faint())
                            })
                            .when(is_dir, |text| text.opacity(0.8))
                            .child(meta),
                    ),
            );
            grid = grid.child(card);
        }
        div().flex_1().min_h_0().flex().child(grid)
    }

    /// Decode small previews off the UI thread, a few at a time, and keep a
    /// bounded number of them. Feeding full-size pictures to gpui's image cache
    /// would keep every decoded bitmap of the folder alive.
    fn request_thumbnail(&mut self, path: String, cx: &mut Context<Self>) {
        if self.thumbnails.contains_key(&path)
            || self.thumbnail_pending.contains(&path)
            || self.thumbnail_failed.contains(&path)
        {
            return;
        }
        self.thumbnail_pending.insert(path);
        if self.thumbnail_task.is_some() {
            return;
        }
        self.thumbnail_task = Some(cx.spawn(async move |this, cx| {
            loop {
                let batch: Vec<String> = match this.update(cx, |this, _| {
                    this.thumbnail_pending
                        .iter()
                        .take(4)
                        .cloned()
                        .collect::<Vec<_>>()
                }) {
                    Ok(batch) => batch,
                    Err(_) => break,
                };
                if batch.is_empty() {
                    break;
                }
                let decoded = cx
                    .background_spawn(async move {
                        batch
                            .into_iter()
                            .map(|path| {
                                let image = dfe_vfs::decode_image_file(
                                    std::path::Path::new(&path),
                                    THUMBNAIL_SIDE,
                                )
                                .ok()
                                .and_then(render_image);
                                (path, image)
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        for (path, image) in decoded {
                            this.thumbnail_pending.remove(&path);
                            match image {
                                Some(image) if this.thumbnails.len() < THUMBNAIL_CACHE => {
                                    this.thumbnails.insert(path, image);
                                }
                                Some(_) => {}
                                None => {
                                    this.thumbnail_failed.insert(path);
                                }
                            }
                        }
                        cx.notify();
                        !this.thumbnail_pending.is_empty()
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
            this.update(cx, |this, _| this.thumbnail_task = None).ok();
        }));
    }

    /// Finder-style columns: every ancestor beside its child, ending at the
    /// open folder. Clicking a folder walks into it.
    fn columns_view(&mut self, cx: &mut Context<Self>) -> Div {
        let columns = self.pane().columns.clone();
        if columns.is_empty() {
            return self.empty_list_state(cx);
        }
        let weak = cx.weak_entity();
        // About two columns stay visible in a narrow pane; deeper levels scroll.
        let column_w = ((self.pane_width() - 8.) / 2.).clamp(150., 240.);
        let mut strip = div()
            .id("columns-scroll")
            .flex_1()
            .min_h_0()
            .overflow_x_scroll()
            .scrollbar_width(px(8.))
            .flex()
            .flex_row();
        let mut entry_ids = 0usize;
        for (column_index, column) in columns.into_iter().enumerate() {
            let mut track = div()
                .id(("column", column_index))
                .w(px(column_w))
                .h_full()
                .flex_none()
                .flex()
                .flex_col()
                .border_r_1()
                .border_color(rgba(theme::border_soft()))
                .child(
                    div()
                        .h(px(30.))
                        .px_2()
                        .flex()
                        .items_center()
                        .flex_none()
                        .border_b_1()
                        .border_color(rgba(theme::border_soft()))
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::faint()))
                        .truncate()
                        .child(crate::state::title_for(&column.path)),
                );
            if column.entries.is_empty() {
                track = track.child(
                    div()
                        .p_3()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::faint()))
                        .child("Empty"),
                );
            }
            for entry in column.entries.clone() {
                entry_ids += 1;
                let is_selected = column.selected.as_deref() == Some(entry.path.as_str());
                let is_dir = entry.kind == EntryKind::Directory;
                let weak = weak.clone();
                let menu_weak = weak.clone();
                let path = entry.path.clone();
                let menu_path = entry.path.clone();
                let opened = entry.clone();
                let ink = if is_dir {
                    theme::amber()
                } else {
                    ui::entry_color(&entry)
                };
                let has_child = is_dir;
                let item = div()
                    .id(("col-entry", entry_ids))
                    .h(px(30.))
                    .mx_1()
                    .px_2()
                    .rounded(px(theme::RADIUS_SM))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .when(is_selected, |row| row.bg(rgba(theme::selected())))
                    .when(!is_selected, |row| {
                        row.hover(|style| style.bg(rgba(theme::hover())))
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        move |event: &MouseDownEvent, _window, cx| {
                            weak.update(cx, |this, cx| {
                                if is_dir {
                                    this.navigate(path.clone(), cx);
                                } else {
                                    let pane = this.pane_mut();
                                    pane.selection = vec![path.clone()];
                                    pane.anchor = None;
                                    this.refresh_visible();
                                    if event.click_count == 2 {
                                        this.open_entry(opened.clone(), cx);
                                    }
                                    cx.notify();
                                }
                            })
                            .ok();
                        },
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        move |event: &MouseDownEvent, _window, cx| {
                            let x = f32::from(event.position.x);
                            let y = f32::from(event.position.y);
                            menu_weak
                                .update(cx, |this, cx| {
                                    this.pane_mut().selection = vec![menu_path.clone()];
                                    this.pane_mut().anchor = None;
                                    this.context_menu =
                                        Some(ContextMenuState::new(x, y, true, None));
                                    cx.notify();
                                })
                                .ok();
                            cx.stop_propagation();
                        },
                    )
                    .child(icons::icon(ui::entry_icon(&entry), 14., ink))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::text_soft()))
                            .child(entry.name.clone()),
                    )
                    .when(has_child, |row| {
                        row.child(icons::icon(icons::CHEVRON_RIGHT, 11., theme::faint()))
                    });
                track = track.child(item);
            }
            strip = strip.child(track);
        }
        div().flex_1().min_h_0().flex().child(strip)
    }

    fn empty_list_state(&mut self, cx: &mut Context<Self>) -> Div {
        let filter_empty = self.pane().filter.is_empty();
        let title = if filter_empty {
            "This folder is empty"
        } else {
            "No matches"
        };
        let hint = if filter_empty {
            "Drop something in here and it will show up."
        } else {
            "Try a different name, or clear the search."
        };
        let action = self.empty_action(cx);
        empty_state_with(icons::FOLDER_OPEN, title, hint, action)
    }
}

fn group_row(label: &str, count: usize, row_index: usize) -> Stateful<Div> {
    div()
        .id(("group", row_index))
        .w_full()
        .h(px(theme::ROW_H))
        .px_4()
        .flex_none()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .text_size(px(theme::FONT_LABEL))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::accent_soft()))
                .child(label.to_string()),
        )
        .child(
            div()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::faint()))
                .child(count.to_string()),
        )
}

fn file_row(
    entry: &EntryInfo,
    row_index: usize,
    selected: bool,
    details: bool,
    full_meta: bool,
    columns: &[Column],
    tag: Option<String>,
) -> Stateful<Div> {
    let mut row = div()
        .id(("row", row_index))
        .w_full()
        .min_w_0()
        .h(px(theme::ROW_H))
        .px(px(if full_meta { 16. } else { 8. }))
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
        .when(selected, |row| row.bg(rgba(theme::selected())))
        .when(!selected, |row| {
            row.hover(|style| {
                style
                    .bg(rgba(theme::hover()))
                    .border_color(rgba(theme::border()))
            })
        })
        .child(ui::entry_badge(entry, 26.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_1p5()
                .when_some(tag, |name, tag| {
                    name.child(
                        div()
                            .size(px(7.))
                            .rounded_full()
                            .flex_none()
                            .bg(rgb(ui::tag_color(&tag))),
                    )
                })
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(theme::FONT_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if entry.hidden {
                            rgb(theme::dim())
                        } else {
                            rgb(theme::text())
                        })
                        .child(entry.name.clone()),
                ),
        );
    if details {
        for column in columns {
            row = row.child(column_cell(entry, *column));
        }
    } else {
        row = row.child(
            div()
                .flex_none()
                .text_size(px(theme::FONT_META))
                .font_features(ui::tnum())
                .text_color(rgb(theme::muted()))
                .child(if entry.kind == EntryKind::Directory {
                    "Folder".to_string()
                } else {
                    format_bytes(entry.size)
                }),
        );
    }
    row
}

/// One Details column cell, sized exactly like its header.
fn column_cell(entry: &EntryInfo, column: Column) -> Div {
    let text = match column {
        Column::Modified => format_date(entry.modified_ms),
        Column::Type => ui::type_label(entry),
        Column::Size => {
            if entry.kind == EntryKind::Directory {
                "—".to_string()
            } else {
                format_bytes(entry.size)
            }
        }
        Column::Created => format_date(entry.created_ms),
        Column::Accessed => format_date(entry.accessed_ms),
        Column::Extension => entry
            .extension
            .as_deref()
            .map(str::to_uppercase)
            .unwrap_or_else(|| "—".to_string()),
        Column::Path => entry.path.clone(),
    };
    div()
        .w(px(column.width()))
        .flex_none()
        .truncate()
        .text_size(px(theme::FONT_META))
        .font_features(ui::tnum())
        .text_color(rgb(theme::muted()))
        .when(column == Column::Size, |cell| cell.justify_end())
        .child(text)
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
                .border_color(rgba(theme::border()))
                .bg(rgba(theme::border_soft()))
                .flex()
                .items_center()
                .justify_center()
                .child(icons::icon(icon, 22., theme::faint())),
        )
        .child(
            div()
                .font_family(theme::DISPLAY_FONT)
                .text_size(px(theme::FONT_BODY))
                .text_color(rgb(theme::muted()))
                .child(title.to_string()),
        )
        .child(
            div()
                .text_size(px(theme::FONT_META))
                .text_color(rgb(theme::faint()))
                .child(hint.to_string()),
        )
        .when_some(action, |state, action| {
            state.child(div().mt_1().child(action))
        })
}

/// GPUI's RenderImage frames are straight-alpha BGRA; previews hand over
/// straight-alpha RGBA, so swap red and blue before wrapping the pixels.
fn render_image(mut image: dfe_vfs::PreviewImage) -> Option<Arc<RenderImage>> {
    for pixel in image.rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(image.width, image.height, image.rgba)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}
