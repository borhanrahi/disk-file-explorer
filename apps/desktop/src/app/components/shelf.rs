//! The Shelf: a holding tray of paths gathered from anywhere, kept across
//! restarts, shown as a floating panel over the workspace.

use std::path::Path;

use gpui::{
    ClickEvent, Context, Div, FontWeight, MouseButton, MouseDownEvent, ParentElement,
    StatefulInteractiveElement, Styled, div, prelude::*, px, rgb, rgba,
};

use crate::app::ExplorerApp;
use crate::icons;
use crate::state::format_bytes;
use crate::{theme, ui};

impl ExplorerApp {
    /// Put every selected row on the Shelf.
    pub(crate) fn shelf_add_selection(&mut self, cx: &mut Context<Self>) {
        let paths = self.pane().selection.clone();
        if paths.is_empty() {
            self.notice = Some("Select something to put on the Shelf".to_string());
            cx.notify();
            return;
        }
        let mut added = 0usize;
        for path in &paths {
            if self.settings.shelf_add(path) {
                added += 1;
            }
        }
        dfe_vfs::settings::save(&self.settings);
        self.notice = Some(if added == 0 {
            "Already on the Shelf".to_string()
        } else {
            format!("Added {added} item(s) to the Shelf")
        });
        cx.notify();
    }

    /// Put one path on the Shelf, from a menu outside the explorer listing.
    pub(crate) fn shelf_add_path(&mut self, path: &str, cx: &mut Context<Self>) {
        let added = self.settings.shelf_add(path);
        if added {
            dfe_vfs::settings::save(&self.settings);
        }
        self.notice = Some(if added {
            format!("Added {path} to the Shelf")
        } else {
            "Already on the Shelf".to_string()
        });
        cx.notify();
    }

    pub(crate) fn shelf_remove(&mut self, path: &str, cx: &mut Context<Self>) {
        self.settings.shelf_remove(path);
        dfe_vfs::settings::save(&self.settings);
        cx.notify();
    }

    pub(crate) fn shelf_clear(&mut self, cx: &mut Context<Self>) {
        self.settings.shelf_clear();
        dfe_vfs::settings::save(&self.settings);
        self.notice = Some("Shelf cleared".to_string());
        cx.notify();
    }

    /// Show a shelf item in the focused pane.
    fn shelf_reveal(&mut self, path: String, cx: &mut Context<Self>) {
        let entry_path = Path::new(&path);
        if entry_path.is_dir() {
            self.navigate(path, cx);
            return;
        }
        let parent = entry_path
            .parent()
            .map(|parent| parent.to_string_lossy().to_string())
            .unwrap_or_else(|| self.current_path());
        self.navigate(parent, cx);
        let pane = self.pane_mut();
        pane.selection = vec![path];
        pane.anchor = None;
        self.refresh_visible();
        cx.notify();
    }

    pub(crate) fn shelf_panel(&mut self, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let items = self.settings.shelf.clone();
        let mut list = div()
            .id("shelf-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scrollbar_width(px(8.))
            .flex()
            .flex_col()
            .gap_1();
        for (index, path) in items.iter().enumerate() {
            let file_name = Path::new(path)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| path.clone());
            let parent = Path::new(path)
                .parent()
                .map(|parent| parent.to_string_lossy().to_string())
                .unwrap_or_default();
            let meta = std::fs::metadata(path).ok();
            let is_dir = meta.as_ref().is_some_and(|meta| meta.is_dir());
            let size = if is_dir {
                "Folder".to_string()
            } else {
                meta.as_ref()
                    .map(|meta| format_bytes(meta.len()))
                    .unwrap_or_else(|| "Missing".to_string())
            };
            let icon = if is_dir {
                icons::FOLDER
            } else {
                let entry = dfe_core::EntryInfo {
                    name: file_name.clone(),
                    path: path.clone(),
                    kind: dfe_core::EntryKind::File,
                    size: meta.as_ref().map(|meta| meta.len()).unwrap_or(0),
                    modified_ms: None,
                    created_ms: None,
                    accessed_ms: None,
                    extension: Path::new(path)
                        .extension()
                        .map(|ext| ext.to_string_lossy().to_lowercase()),
                    hidden: false,
                    readonly: false,
                    symlink: false,
                };
                ui::entry_icon(&entry)
            };
            let reveal = path.clone();
            let remove = path.clone();
            list = list.child(
                div()
                    .id(("shelf-item", index))
                    .min_h(px(46.))
                    .px_2()
                    .py_1()
                    .rounded(px(theme::RADIUS_MD))
                    .border_1()
                    .border_color(rgba(theme::border_soft()))
                    .bg(rgb(theme::raised()))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::raised_hover())))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            if event.click_count == 2 {
                                crate::app::open_path(&reveal);
                            } else {
                                this.shelf_reveal(reveal.clone(), cx);
                            }
                        }),
                    )
                    .child(icons::icon(icon, 16., theme::accent_soft()))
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
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::text()))
                                    .child(file_name),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(theme::FONT_TINY))
                                    .text_color(rgb(theme::faint()))
                                    .child(format!("{size} · {parent}")),
                            ),
                    )
                    .child(
                        ui::icon_button(("shelf-remove", index), icons::X, false).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.shelf_remove(&remove, cx);
                            }),
                        ),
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
                    .text_color(rgb(theme::faint()))
                    .child(icons::icon(icons::ARCHIVE, 22., theme::faint()))
                    .child("Select files and press Ctrl Shift A")
                    .child(
                        div()
                            .text_size(px(theme::FONT_TINY))
                            .child("They wait here until you clear them."),
                    ),
            );
        }

        div()
            .id("shelf-panel")
            .absolute()
            .right(px(16.))
            .bottom(px(72.))
            .w(px((self.window_width - 32.).min(380.)))
            .max_h(px(460.))
            .rounded(px(theme::RADIUS_XL))
            .border_1()
            .border_color(rgba(theme::border_strong()))
            .bg(rgb(theme::popover()))
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
            )
            .child(
                div()
                    .h(px(46.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .border_b_1()
                    .border_color(rgba(theme::border_soft()))
                    .child(icons::icon(icons::ARCHIVE, 15., theme::accent()))
                    .child(
                        div()
                            .font_family(theme::DISPLAY_FONT)
                            .text_size(px(theme::FONT_TITLE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::text()))
                            .child("Shelf"),
                    )
                    .child(ui::badge(items.len().to_string()))
                    .child(div().flex_1())
                    .when(!items.is_empty(), |header| {
                        header.child(
                            div()
                                .id("shelf-clear")
                                .h(px(24.))
                                .px_2()
                                .rounded(px(theme::RADIUS_SM))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_size(px(theme::FONT_TINY))
                                .text_color(rgb(theme::muted()))
                                .hover(|style| style.bg(rgba(theme::hover())))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.shelf_clear(cx);
                                }))
                                .child("Clear"),
                        )
                    })
                    .child(
                        ui::icon_button("shelf-close", icons::X, false).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.toggle_shelf(cx);
                            },
                        )),
                    ),
            )
            .child(div().flex_1().min_h_0().p_2().flex().flex_col().child(list))
            .child(
                div()
                    .flex_none()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(rgba(theme::border_soft()))
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::faint()))
                    .child(if let Some(last) = items.last() {
                        let _ = last;
                        format!("{} item(s) held across restarts", items.len())
                    } else {
                        "Double-click an item to open it".to_string()
                    }),
            )
    }
}

