//! The Ctrl-K command palette.

use gpui::{
    Animation, AnimationExt, ClickEvent, Context, Div, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, div, ease_out_quint, millis, prelude::*, px, rgb, rgba,
};

use crate::app::ExplorerApp;
use crate::icons;
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn palette(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let items = self.filtered_palette();
        let active = self.palette_active.min(items.len().saturating_sub(1));
        let query = self.palette_query.clone();
        let placeholder = query.is_empty();
        let mut list = div()
            .id("palette-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scrollbar_width(px(8.))
            .p_1p5();

        for (index, item) in items.iter().enumerate() {
            let is_active = index == active;
            let icon = item.icon;
            let label = item.label.clone();
            let hint = item.hint.clone();
            list = list.child(
                div()
                    .id(("palette-item", index))
                    .h(px(38.))
                    .px_2()
                    .rounded(px(theme::RADIUS_SM))
                    .border_1()
                    .border_color(if is_active {
                        rgba(theme::accent_alpha(0x33))
                    } else {
                        rgba(0x00000000)
                    })
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .when(is_active, |row| row.bg(rgba(theme::selected())))
                    .when(!is_active, |row| {
                        row.hover(|style| style.bg(rgba(theme::hover())))
                    })
                    .active(|style| style.opacity(0.85))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.palette_active = index;
                        this.run_palette(cx);
                    }))
                    .child(icons::icon(
                        icon,
                        15.,
                        if is_active {
                            theme::accent_soft()
                        } else {
                            theme::muted()
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::text_soft()))
                            .child(label),
                    )
                    .child(
                        div()
                            .max_w(px(200.))
                            .truncate()
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::faint()))
                            .child(hint),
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
                    .child(icons::icon(icons::SEARCH, 20., theme::faint()))
                    .child("No matching places or commands"),
            );
        }

        let panel = div()
            .w(px((self.window_width - 48.).min(600.)))
            .h(px((self.window_height - 96.).min(440.)))
            .rounded(px(theme::RADIUS_XL))
            .border_1()
            .border_color(rgba(theme::border_strong()))
            .bg(rgb(theme::popover()))
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .with_animation(
                ("palette-in", self.palette_open as usize),
                Animation::new(millis(theme::MOTION_BASE)).with_easing(ease_out_quint()),
                |panel, delta| panel.opacity(delta).mt(px(8. * (1. - delta))),
            )
            .child(
                div()
                    .h(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .border_b_1()
                    .border_color(rgba(theme::border_soft()))
                    .child(icons::icon(icons::SEARCH, 16., theme::faint()))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(theme::FONT_BODY))
                            .text_color(if placeholder {
                                rgb(theme::faint())
                            } else {
                                rgb(theme::text())
                            })
                            .child(if placeholder {
                                "Jump to a folder or run a command…".to_string()
                            } else {
                                query.clone()
                            }),
                    )
                    .child(div().w(px(1.)).h(px(14.)).bg(rgb(theme::accent_soft())))
                    .child(ui::kbd("esc")),
            )
            .child(list)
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
                    .child(ui::kbd("↑↓"))
                    .child("navigate")
                    .child(ui::kbd("↵"))
                    .child("open")
                    .child(ui::kbd("esc"))
                    .child("close")
                    .child(div().flex_1())
                    .child(format!("{} results", items.len())),
            );

        div()
            .id("palette-screen")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .flex()
            .justify_center()
            .items_center()
            .bg(rgba(theme::scrim()))
            .child(panel)
    }
}
