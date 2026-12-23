//! The floating bottom dock: status, module switcher and clipboard action.

use std::sync::atomic::Ordering;

use dfe_core::EntryKind;
use gpui::{
    Animation, AnimationExt, ClickEvent, Context, Div, FontWeight, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, div, millis, prelude::*, px, relative, rgb, rgba,
};

use crate::app::{AppPage, ExplorerApp};
use crate::icons;
use crate::state::format_bytes;
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn dock(&mut self, cx: &mut Context<Self>) -> Div {
        let visible = self.pane().visible.clone();
        let folders = visible
            .iter()
            .filter(|entry| entry.kind == EntryKind::Directory)
            .count();
        let files = visible.len().saturating_sub(folders);
        let size: u64 = visible
            .iter()
            .filter(|entry| entry.kind == EntryKind::File)
            .map(|entry| entry.size)
            .sum();
        let right = if self.transfer.is_some() {
            self.transfer_pill(cx)
        } else if self.nearby.has_active_transfer() {
            self.nearby_transfer_pill(cx)
        } else {
            self.paste_pill(cx)
        };
        let compact = self.window_width < 980.;

        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_3()
            .pb_3()
            .when(compact, |dock| dock.justify_center())
            .when(!compact, |dock| {
                dock.child(
                    div()
                        .rounded_full()
                        .bg(rgb(theme::popover()))
                        .shadow_sm()
                        .px_4()
                        .py_2()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().size(px(8.)).rounded_full().bg(rgb(theme::accent())))
                        .child(
                            div()
                                .text_size(px(theme::FONT_UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::text()))
                                .child("GPUI-CE"),
                        )
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .font_features(ui::tnum())
                                .text_size(px(theme::FONT_TINY))
                                .text_color(rgb(theme::muted()))
                                .child(format!(
                                    "{folders} folders · {files} files · {}",
                                    format_bytes(size)
                                )),
                        )
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::FONT_TINY))
                                .text_color(rgb(theme::faint()))
                                .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
                        ),
                )
            })
            .child(
                div()
                    .rounded_full()
                    .bg(rgb(theme::popover()))
                    .shadow_sm()
                    .p(px(4.))
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        dock_button(
                            "dock-explorer",
                            icons::FOLDER,
                            theme::folder_periwinkle(),
                            theme::on_folder_periwinkle(),
                            self.page == AppPage::Explorer,
                            "Explorer",
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.set_page(AppPage::Explorer, cx);
                            },
                        )),
                    )
                    .child(
                        dock_button(
                            "dock-disk",
                            icons::HARD_DRIVE,
                            theme::folder_amber(),
                            theme::on_folder_amber(),
                            false,
                            "Disk Analyzer",
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.open_disk_analyzer(cx);
                            },
                        )),
                    )
                    .child(
                        dock_button(
                            "dock-storage",
                            icons::DATABASE,
                            theme::folder_periwinkle(),
                            theme::on_folder_periwinkle(),
                            self.page == AppPage::Storage,
                            "Storage",
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.open_storage(cx);
                            },
                        )),
                    )
                    .child(
                        dock_button(
                            "dock-junk",
                            icons::TRASH_2,
                            theme::folder_rose(),
                            theme::on_folder_rose(),
                            self.page == AppPage::JunkCleaner,
                            "Junk Cleaner",
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.open_junk_cleaner(cx);
                            },
                        )),
                    )
                    .child(
                        dock_button(
                            "dock-media",
                            icons::VIDEO,
                            theme::folder_rose(),
                            theme::on_folder_rose(),
                            false,
                            "Media Engine",
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.open_quick_look(cx);
                            },
                        )),
                    )
                    .child(
                        dock_button(
                            "dock-uninstall",
                            icons::PACKAGE,
                            theme::folder_mint(),
                            theme::on_folder_mint(),
                            self.page == AppPage::Uninstaller,
                            "Uninstaller",
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.open_uninstaller(cx);
                            },
                        )),
                    ),
            )
            .child(right)
    }

    fn transfer_pill(&self, cx: &mut Context<Self>) -> Div {
        let Some(transfer) = &self.transfer else {
            return div();
        };
        let ratio = transfer.progress.ratio();
        let done = transfer.progress.done.load(Ordering::Relaxed);
        let total = transfer.progress.total.load(Ordering::Relaxed);
        let percent = (ratio * 100.).round() as u32;
        div()
            .rounded_full()
            .bg(rgb(theme::popover()))
            .shadow_sm()
            .pl_3()
            .pr_2()
            .py_1p5()
            .flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .size(px(28.))
                    .rounded_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgba(theme::accent_wash()))
                    .child(
                        div()
                            .with_animation(
                                "transfer-pulse",
                                Animation::new(millis(800)).repeat(),
                                |icon, delta| icon.opacity(0.45 + 0.55 * delta),
                            )
                            .child(icons::icon(icons::COPY, 14., theme::accent())),
                    ),
            )
            .child(
                div()
                    .w(px(190.))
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
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(theme::FONT_TINY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::text_soft()))
                                    .child(transfer.label.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .font_family(theme::MONO_FONT)
                                    .font_features(ui::tnum())
                                    .text_size(px(theme::FONT_TINY))
                                    .text_color(rgb(theme::accent()))
                                    .child(format!("{percent}%")),
                            ),
                    )
                    .child(
                        div()
                            .h(px(6.))
                            .w_full()
                            .rounded_full()
                            .overflow_hidden()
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
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .font_features(ui::tnum())
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::faint()))
                    .child(format!("{} / {}", format_bytes(done), format_bytes(total))),
            )
            .child(
                div()
                    .id("transfer-cancel")
                    .size(px(20.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgba(theme::hover_strong())))
                    .active(|style| style.opacity(0.7))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(transfer) = &this.transfer {
                            transfer.progress.cancel();
                        }
                        cx.notify();
                    }))
                    .child(icons::icon(icons::X, 11., theme::muted())),
            )
    }

    fn paste_pill(&self, cx: &mut Context<Self>) -> Div {
        div()
            .rounded_full()
            .bg(rgb(theme::popover()))
            .shadow_sm()
            .when(self.window_width < 780., |pill| pill.px_2())
            .when(self.window_width >= 780., |pill| pill.px_4())
            .py_2()
            .flex()
            .items_center()
            .gap_2()
            .child(icons::icon(icons::TERMINAL, 15., theme::accent()))
            .when(self.window_width >= 780., |pill| {
                pill.child(
                    div()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::muted()))
                        .child("IFileOperation"),
                )
            })
            .child(
                div()
                    .id("dock-paste")
                    .rounded_full()
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .text_size(px(theme::FONT_UI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::accent()))
                    .hover(|style| style.bg(rgba(theme::accent_wash())))
                    .active(|style| style.opacity(0.8))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.paste(cx)))
                    .child("Paste"),
            )
    }
}

fn dock_button(
    id: &'static str,
    icon: &'static [u8],
    background: u32,
    foreground: u32,
    active: bool,
    tip: &'static str,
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
        .when(!active, |button| button.hover(|style| style.opacity(0.9)))
        .active(|style| style.opacity(0.8))
        .tooltip(ui::tooltip(tip))
        .child(icons::icon(icon, 18., foreground))
}
