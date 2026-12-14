//! Browser-style tab strip with the Kestrel brand and command trigger.

use gpui::{
    ClickEvent, Context, Div, FontWeight, MouseButton, MouseDownEvent, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, millis, prelude::*, px, rgb, rgba,
};

use crate::app::ExplorerApp;
use crate::icons;
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn tab_strip(&mut self, cx: &mut Context<Self>) -> Div {
        let active = self.active;
        let count = self.tabs.len();
        let mut row = div()
            .h(px(theme::TAB_STRIP_H))
            .flex_none()
            .flex()
            .items_center()
            .bg(rgb(theme::WINDOW))
            .gap_3()
            .px_3()
            .border_b_1()
            .border_color(rgba(theme::BORDER_SOFT))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_none()
                    .child(
                        div()
                            .size(px(34.))
                            .rounded_full()
                            .bg(rgb(theme::ACCENT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icons::icon(icons::FOLDER, 18., theme::ON_ACCENT)),
                    )
                    .child(
                        div()
                            .font_family(theme::DISPLAY_FONT)
                            .text_size(px(theme::FONT_HEADLINE))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT))
                            .child("Kestrel"),
                    ),
            );

        let mut tabs = div()
            .flex()
            .items_center()
            .gap_1()
            .p(px(3.))
            .rounded_full()
            .bg(rgba(theme::HOVER));

        for index in 0..count {
            let is_active = index == active;
            let title = self.tabs[index].title.clone();
            let group: SharedString = format!("tab-{index}").into();
            let mut tab = div()
                .id(("tab", index))
                .group(group.clone())
                .h(px(theme::TAB_H))
                .px_3()
                .rounded_full()
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(theme::FONT_UI))
                .text_color(if is_active {
                    rgb(theme::TEXT)
                } else {
                    rgb(theme::MUTED)
                })
                .when(is_active, |tab| {
                    tab.bg(rgb(theme::RAISED))
                        .border_1()
                        .border_color(rgba(theme::BORDER_STRONG))
                })
                .when(!is_active, |tab| {
                    tab.hover(|style| {
                        style
                            .bg(rgba(theme::HOVER))
                            .text_color(rgb(theme::TEXT_SOFT))
                    })
                })
                .active(|style| style.opacity(0.85))
                .transitions(|transitions| {
                    transitions
                        .bg(millis(theme::MOTION_FAST))
                        .text_color(millis(theme::MOTION_FAST))
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.activate_tab(index, cx);
                }))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        this.close_tab(index, cx);
                    }),
                )
                .child(icons::icon(
                    icons::FOLDER,
                    14.,
                    if is_active {
                        theme::ACCENT
                    } else {
                        theme::FAINT
                    },
                ))
                .child(div().max_w(px(160.)).truncate().child(title));

            if count > 1 {
                tab = tab.child(
                    div()
                        .id(("tab-close", index))
                        .size(px(18.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .opacity(if is_active { 1. } else { 0. })
                        .group_hover(group, |style| style.opacity(1.))
                        .hover(|style| style.bg(rgba(theme::HOVER_STRONG)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.close_tab(index, cx);
                        }))
                        .child(icons::icon(icons::X, 11., theme::MUTED)),
                );
            }
            tabs = tabs.child(tab);
        }

        tabs = tabs.child(
            div()
                .id("new-tab")
                .size(px(28.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|style| style.bg(rgba(theme::HOVER_STRONG)))
                .active(|style| style.opacity(0.7))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.new_tab(cx)))
                .child(icons::icon(icons::PLUS, 14., theme::MUTED)),
        );
        row = row
            .child(tabs)
            .child(div().flex_1())
            .child(
                div()
                    .id("palette-open")
                    .h(px(30.))
                    .px_3()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .gap_1()
                    .border_1()
                    .border_color(rgba(theme::BORDER))
                    .bg(rgb(theme::RAISED))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::RAISED_HOVER)))
                    .active(|style| style.opacity(0.8))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.palette_open = true;
                        this.palette_query.clear();
                        this.palette_active = 0;
                        cx.notify();
                    }))
                    .child(icons::icon(icons::COMMAND, 13., theme::ACCENT))
                    .child(
                        div()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::TEXT_SOFT))
                            .child("Command"),
                    )
                    .child(ui::kbd("Ctrl K")),
            );
        row
    }
}
