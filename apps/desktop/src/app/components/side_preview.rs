//! The right-hand live preview pane beside the file list.

use gpui::{
    ClickEvent, Context, Div, FontWeight, ParentElement, StatefulInteractiveElement,
    Styled, div, prelude::*, px, rgb, rgba,
};

use crate::app::ExplorerApp;
use super::quick_look::preview_body_for;
use crate::icons;
use crate::state::{format_bytes, format_date};
use crate::{theme, ui};

const PREVIEW_W: f32 = 320.;

impl ExplorerApp {
    /// The preview keeps the list usable when the pane is narrow.
    fn preview_width(&self) -> f32 {
        let pane = self.pane_width();
        if pane < 540. {
            180.
        } else if pane < 780. {
            240.
        } else {
            PREVIEW_W
        }
    }
}


impl ExplorerApp {
    pub(crate) fn preview_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let look = self.side_preview.clone();
        let preview_width = self.preview_width();
        let bottom = self.settings.preview_bottom;
        let body_width = if bottom {
            (self.window_width - self.sidebar_width() - 48.).max(200.)
        } else {
            preview_width - 24.
        };
        let body_height = if bottom { 170. } else { 420. };
        let mut pane = div()
            .when(bottom, |pane| {
                pane.w_full().h(px(250.)).flex_none().border_t_1()
            })
            .when(!bottom, |pane| {
                pane.w(px(preview_width)).h_full().flex_none().border_l_1()
            })
            .flex()
            .flex_col()
            .border_color(rgba(theme::border_soft()))
            .bg(rgb(theme::popover()))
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
                    .child("Preview")
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("preview-close")
                            .size(px(22.))
                            .rounded(px(theme::RADIUS_XS))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|style| style.bg(rgba(theme::hover_strong())))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.toggle_preview(cx);
                            }))
                            .child(icons::icon(icons::X, 12., theme::muted())),
                    ),
            );

        match look {
            None => {
                pane = pane.child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .p_6()
                        .child(icons::icon(icons::EYE, 22., theme::faint()))
                        .child(
                            div()
                                .text_size(px(theme::FONT_META))
                                .text_color(rgb(theme::faint()))
                                .child("Select a file to preview it here."),
                        ),
                );
            }
            Some(look) => {
                let entry = look.entry.clone();
                let body = preview_body_for(
                    &entry,
                    &look.body,
                    1.0,
                    body_width,
                    body_height,
                    "side-preview",
                );
                pane = pane
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .child(ui::entry_badge(&entry, 26.))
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
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::text()))
                                            .child(entry.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(theme::FONT_TINY))
                                            .text_color(rgb(theme::faint()))
                                            .child(format!(
                                                "{} · {}",
                                                ui::type_label(&entry),
                                                format_bytes(entry.size)
                                            )),
                                    ),
                            ),
                    )
                    .child(div().flex_1().min_h_0().flex().child(body))
                    .child(
                        div()
                            .flex_none()
                            .px_3()
                            .py_2()
                            .border_t_1()
                            .border_color(rgba(theme::border_soft()))
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::faint()))
                            .child(format_date(entry.modified_ms))
                            .child(div().flex_1())
                            .child("Space for full quick look"),
                    );
            }
        }
        pane
    }
}
