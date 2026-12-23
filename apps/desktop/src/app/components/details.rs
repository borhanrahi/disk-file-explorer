//! The right-hand details inspector.

use dfe_core::{EntryInfo, EntryKind};
use gpui::{
    AnimationExt, AnyElement, ClickEvent, Context, Div, FontWeight, ParentElement, SpringAnimation,
    Stateful, Styled, div, prelude::*, px, rgb, rgba, spring,
};

use crate::app::{ExplorerApp, group_label};
use crate::icons;
use crate::state::{format_bytes, format_date};
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn details_panel(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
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
            .bg(rgb(theme::popover()))
            .shadow_lg()
            .when(self.details_open, |panel| {
                panel.border_1().border_color(rgba(theme::border()))
            })
            // Keep hover and clicks on the panel from selecting rows behind it.
            .occlude()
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
                            .border_color(rgba(theme::border_soft()))
                            .text_size(px(theme::FONT_LABEL))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::muted()))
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
                                    .hover(|style| style.bg(rgba(theme::hover_strong())))
                                    .active(|style| style.opacity(0.7))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.details_open = false;
                                        cx.notify();
                                    }))
                                    .tooltip(ui::tooltip("Close details"))
                                    .child(icons::icon(icons::X, 12., theme::muted())),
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
                            .border_color(rgba(theme::border_soft()))
                            .child(
                                div()
                                    .id("details-terminal")
                                    .h(px(30.))
                                    .w_full()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(rgba(theme::border()))
                                    .bg(rgb(theme::raised()))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap_2()
                                    .cursor_pointer()
                                    .text_size(px(theme::FONT_UI))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::text_soft()))
                                    .hover(|style| {
                                        style
                                            .bg(rgb(theme::raised_hover()))
                                            .border_color(rgba(theme::border_strong()))
                                    })
                                    .active(|style| style.opacity(0.8))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.open_terminal(cx);
                                    }))
                                    .child(icons::icon(icons::TERMINAL, 14., theme::accent_soft()))
                                    .child("Open in Terminal"),
                            ),
                    ),
            )
    }

    pub(crate) fn details_content(
        &mut self,
        entry: &EntryInfo,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let color = ui::entry_color(entry);
        let path = entry.path.clone();
        let reveal_target = entry.path.clone();
        let open_entry = entry.clone();
        let is_dir = entry.kind == EntryKind::Directory;
        let folder_size = self.folder_sizes.get(&entry.path).copied();
        let folder_size_busy = self.folder_size_calculating.as_deref() == Some(entry.path.as_str());
        let folder_size_path = entry.path.clone();

        div()
            .id("details-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scrollbar_width(px(8.))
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
                    .border_color(rgba(theme::border()))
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
                                .bg(rgba(theme::border_soft()))
                                .text_size(px(theme::FONT_TINY))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme::faint()))
                                .child(extension.to_uppercase()),
                        )
                    }),
            )
            .child(
                div()
                    .font_family(theme::DISPLAY_FONT)
                    .text_size(px(theme::FONT_TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::text()))
                    .flex_shrink_0()
                    .line_clamp(2)
                    .child(entry.name.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::muted()))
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
                            .bg(rgba(theme::accent_wash()))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_1()
                            .cursor_pointer()
                            .text_size(px(theme::FONT_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::accent_soft()))
                            .hover(|style| style.bg(rgba(theme::accent_alpha(0x26))))
                            .active(|style| style.opacity(0.8))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.open_quick_look(cx);
                            }))
                            .child(icons::icon(icons::EYE, 13., theme::accent_soft()))
                            .child("Quick look")
                            .child(ui::kbd("space")),
                    )
                    .child(
                        ui::icon_button("details-open", icons::EXTERNAL_LINK, false)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.open_entry(open_entry.clone(), cx);
                            }))
                            .tooltip(ui::tooltip("Open")),
                    )
                    .child(
                        ui::icon_button("details-reveal", icons::FOLDER_SEARCH, false)
                            .on_click(cx.listener({
                                let target = reveal_target.clone();
                                move |this, _: &ClickEvent, _, cx| {
                                    this.reveal_in_new_tab(target.clone(), cx);
                                }
                            }))
                            .tooltip(ui::tooltip("Reveal in a new tab")),
                    )
                    .child(
                        ui::icon_button("details-copy", icons::COPY, false)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.copy_path(path.clone(), cx);
                            }))
                            .tooltip(ui::tooltip("Copy full path")),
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
                    .when(!is_dir, |meta| {
                        meta.child(ui::meta_row("Size", format_bytes(entry.size)))
                    })
                    .when(is_dir, |meta| {
                        meta.child(match folder_size {
                            Some(size) => ui::meta_row("Size", format_bytes(size)),
                            None => div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .py_1p5()
                                .border_b_1()
                                .border_color(rgba(theme::border_soft()))
                                .child(
                                    div()
                                        .text_size(px(theme::FONT_LABEL))
                                        .text_color(rgb(theme::faint()))
                                        .child("Size"),
                                )
                                .child(
                                    div()
                                        .id("details-folder-size")
                                        .h(px(24.))
                                        .px_2()
                                        .rounded(px(theme::RADIUS_SM))
                                        .border_1()
                                        .border_color(rgba(theme::border()))
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .cursor_pointer()
                                        .text_size(px(theme::FONT_META))
                                        .text_color(rgb(theme::accent_soft()))
                                        .hover(|style| style.bg(rgba(theme::hover())))
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, _, cx| {
                                                this.calculate_folder_size(
                                                    folder_size_path.clone(),
                                                    cx,
                                                );
                                            },
                                        ))
                                        .child(icons::icon(
                                            icons::ROTATE_CW,
                                            12.,
                                            theme::accent_soft(),
                                        ))
                                        .child(if folder_size_busy {
                                            "Calculating…"
                                        } else {
                                            "Calculate"
                                        }),
                                ),
                        })
                    })
                    .when_some(entry.extension.clone(), |meta, extension| {
                        meta.child(ui::meta_row("Extension", format!(".{extension}")))
                    })
                    .when_some(
                        self.settings.tag_for(&entry.path).map(str::to_string),
                        |meta, tag| meta.child(ui::meta_row("Colour tag", ui::tag_label(&tag))),
                    ),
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
                    .child(ui::meta_row_mono(
                        "Path",
                        dfe_vfs::recycle_original_path(&entry.path)
                            .unwrap_or_else(|| entry.path.clone()),
                    )),
            )
            .when(entry.kind != EntryKind::Directory, |panel| {
                let extension = entry
                    .extension
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let media = dfe_vfs::is_media_file(std::path::Path::new(&entry.path));
                let builtin = self.settings.uses_builtin_media_player(&extension);
                let explicit = self
                    .settings
                    .open_with_choice(&extension)
                    .map(str::to_string);
                let open_path_for_dialog = entry.path.clone();
                panel.child(
                    div()
                        .mt_2()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(group_label("OPENS WITH"))
                        .when(media, |section| {
                            section
                                .child(
                                    div()
                                        .id("details-open-kestrel")
                                        .h(px(28.))
                                        .px_2()
                                        .rounded(px(theme::RADIUS_SM))
                                        .border_1()
                                        .border_color(rgba(if builtin {
                                            theme::accent()
                                        } else {
                                            theme::border()
                                        }))
                                        .when(builtin, |row| row.bg(rgba(theme::accent_wash())))
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .cursor_pointer()
                                        .text_size(px(theme::FONT_META))
                                        .text_color(rgb(if builtin {
                                            theme::accent_soft()
                                        } else {
                                            theme::text_soft()
                                        }))
                                        .hover(|style| style.bg(rgba(theme::hover())))
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, _, cx| {
                                                let ext = this
                                                    .selected_entry()
                                                    .and_then(|entry| entry.extension.clone())
                                                    .unwrap_or_default();
                                                this.settings.set_open_with(&ext, Some("kestrel"));
                                                dfe_vfs::settings::save(&this.settings);
                                                cx.notify();
                                            },
                                        ))
                                        .child(icons::icon(
                                            icons::VIDEO,
                                            13.,
                                            if builtin {
                                                theme::accent()
                                            } else {
                                                theme::muted()
                                            },
                                        ))
                                        .child("RustEx Media Engine")
                                        .child(div().flex_1())
                                        .when(builtin, |row| {
                                            row.child(icons::icon(
                                                icons::CHECK,
                                                12.,
                                                theme::accent(),
                                            ))
                                        }),
                                )
                                .child(
                                    div()
                                        .id("details-open-system")
                                        .h(px(28.))
                                        .px_2()
                                        .rounded(px(theme::RADIUS_SM))
                                        .border_1()
                                        .border_color(rgba(
                                            if explicit.as_deref() == Some("system") {
                                                theme::accent()
                                            } else {
                                                theme::border()
                                            },
                                        ))
                                        .when(explicit.as_deref() == Some("system"), |row| {
                                            row.bg(rgba(theme::accent_wash()))
                                        })
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .cursor_pointer()
                                        .text_size(px(theme::FONT_META))
                                        .text_color(rgb(if explicit.as_deref() == Some("system") {
                                            theme::accent_soft()
                                        } else {
                                            theme::text_soft()
                                        }))
                                        .hover(|style| style.bg(rgba(theme::hover())))
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, _, cx| {
                                                let ext = this
                                                    .selected_entry()
                                                    .and_then(|entry| entry.extension.clone())
                                                    .unwrap_or_default();
                                                this.settings.set_open_with(&ext, Some("system"));
                                                dfe_vfs::settings::save(&this.settings);
                                                cx.notify();
                                            },
                                        ))
                                        .child(icons::icon(icons::APP_WINDOW, 13., theme::muted()))
                                        .child("Windows default")
                                        .child(div().flex_1())
                                        .when(explicit.as_deref() == Some("system"), |row| {
                                            row.child(icons::icon(
                                                icons::CHECK,
                                                12.,
                                                theme::accent(),
                                            ))
                                        }),
                                )
                        })
                        .child(
                            div()
                                .id("details-open-with")
                                .h(px(28.))
                                .px_2()
                                .rounded(px(theme::RADIUS_SM))
                                .border_1()
                                .border_color(rgba(theme::border()))
                                .flex()
                                .items_center()
                                .gap_2()
                                .cursor_pointer()
                                .text_size(px(theme::FONT_META))
                                .text_color(rgb(theme::text_soft()))
                                .hover(|style| style.bg(rgba(theme::hover())))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    super::context_menu::open_with(&open_path_for_dialog);
                                    this.notice =
                                        Some("Choose an app in the Windows dialog".to_string());
                                    cx.notify();
                                }))
                                .child(icons::icon(icons::EXTERNAL_LINK, 13., theme::muted()))
                                .child("Choose another app…"),
                        ),
                )
            })
    }

    /// Compute a folder's total size in the background and remember it.
    pub(crate) fn calculate_folder_size(&mut self, path: String, cx: &mut Context<Self>) {
        if self.folder_sizes.contains_key(&path) || self.folder_size_calculating.is_some() {
            return;
        }
        self.folder_size_calculating = Some(path.clone());
        cx.notify();
        self.folder_size_task = Some(cx.spawn(async move |this, cx| {
            let key = path.clone();
            let size = cx
                .background_spawn(async move { dfe_vfs::dir_size(std::path::Path::new(&path)) })
                .await;
            this.update(cx, |this, cx| {
                this.folder_sizes.insert(key, size);
                this.folder_size_calculating = None;
                this.folder_size_task = None;
                cx.notify();
            })
            .ok();
        }));
    }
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
                .border_color(rgba(theme::border()))
                .bg(rgba(theme::border_soft()))
                .flex()
                .items_center()
                .justify_center()
                .child(icons::icon(icons::MOUSE_POINTER, 18., theme::faint())),
        )
        .child(
            div()
                .text_size(px(theme::FONT_META))
                .text_color(rgb(theme::faint()))
                .child("Select a file or folder to inspect it."),
        )
}
