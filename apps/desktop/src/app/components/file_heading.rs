//! Folder headline, quick filter chips and the inline name editor.

use dfe_core::EntryKind;
use gpui::{
    ClickEvent, Context, Div, FontWeight, ParentElement, Styled, div, prelude::*, px, rgb, rgba,
};

use crate::app::ExplorerApp;
use crate::state::QuickFilter;
use crate::icons;
use crate::state::format_bytes;
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn folder_heading(&self) -> Div {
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
                            .text_color(rgb(theme::text()))
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .font_features(ui::tnum())
                            .text_size(px(theme::FONT_META))
                            .text_color(rgb(theme::muted()))
                            .child(format!("{count} items · {}", format_bytes(size))),
                    ),
            )
    }

    pub(crate) fn filter_chips(&mut self, cx: &mut Context<Self>) -> Div {
        let mut row = div()
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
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
            let active = self.pane().quick_filter == chip;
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
                        rgba(theme::border())
                    })
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(theme::FONT_TINY))
                    .text_color(if active {
                        rgb(theme::accent_soft())
                    } else {
                        rgb(theme::muted())
                    })
                    .when(active, |chip| chip.bg(rgba(theme::accent_wash())))
                    .when(!active, |chip| {
                        chip.hover(|style| style.bg(rgba(theme::hover())))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.pane_mut().quick_filter = chip;
                        this.refresh_visible();
                        cx.notify();
                    }))
                    .child(chip.label()),
            );
        }
        row
    }

    pub(crate) fn name_edit_row(&mut self) -> Div {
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
            .child(icons::icon(icons::PENCIL, 14., theme::accent_soft()))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(theme::FONT_BODY))
                    .text_color(rgb(theme::text()))
                    .child(draft),
            )
            .child(div().w(px(1.)).h(px(14.)).bg(rgb(theme::accent_soft())))
            .child(div().flex_1())
            .child(ui::kbd("esc"))
            .child(ui::kbd("enter"))
    }
}
