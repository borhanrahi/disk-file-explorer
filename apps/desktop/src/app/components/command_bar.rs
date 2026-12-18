//! Toolbar: sort, view mode, hidden files, refresh and details.

use gpui::{
    ClickEvent, Context, Div, FontWeight, ParentElement, Stateful, StatefulInteractiveElement,
    Styled, div, prelude::*, px, rgb, rgba,
};

use crate::app::ExplorerApp;
use crate::icons;
use crate::state::ViewMode;
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn command_bar(&mut self, cx: &mut Context<Self>) -> Div {
        let sort_icon = if self.pane().sort_dir > 0 {
            icons::CHEVRON_DOWN
        } else {
            icons::CHEVRON_RIGHT
        };
        div()
            .h(px(theme::COMMAND_BAR_H))
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .px_3()
            .pb_1()
            .child(
                div()
                    .id("sort-pill")
                    .h(px(30.))
                    .px_3()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgba(theme::HOVER_STRONG)))
                    .active(|style| style.opacity(0.8))
                    .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                        let position = event.position();
                        this.sort_menu_pos =
                            (f32::from(position.x), f32::from(position.y));
                        this.sort_menu_open = !this.sort_menu_open;
                        cx.notify();
                    }))
                    .child(icons::icon(icons::ARROW_UP_DOWN, 14., theme::MUTED))
                    .child(
                        div()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::TEXT_SOFT))
                            .child(self.sort_label()),
                    )
                    .child(icons::icon(sort_icon, 12., theme::FAINT)),
            )
            .child({
                let mut switcher = div()
                    .flex()
                    .items_center()
                    .p(px(2.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgba(theme::BORDER))
                    .bg(rgb(theme::RAISED));
                for (index, mode) in ViewMode::ALL.into_iter().enumerate() {
                    switcher = switcher.child(
                        view_tab(index, mode, self.pane().view == mode)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.set_view(mode);
                                cx.notify();
                            })),
                    );
                }
                switcher
            })
            .child(self.view_menu_button(cx))
            .child(ui::divider())
            .child(
                div()
                    .id("toggle-hidden")
                    .h(px(28.))
                    .px_2()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .text_size(px(theme::FONT_UI))
                    .font_weight(FontWeight::MEDIUM)
                    .when(self.pane().show_hidden, |button| {
                        button
                            .bg(rgba(theme::ACCENT_WASH))
                            .text_color(rgb(theme::ACCENT))
                    })
                    .when(!self.pane().show_hidden, |button| {
                        button
                            .text_color(rgb(theme::MUTED))
                            .hover(|style| style.bg(rgba(theme::HOVER)))
                    })
                    
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let hidden = this.pane().show_hidden;
                        this.pane_mut().show_hidden = !hidden;
                        this.refresh_visible();
                        this.remember_layout();
                        cx.notify();
                    }))
                    .child(icons::icon(
                        if self.pane().show_hidden {
                            icons::EYE
                        } else {
                            icons::EYE_OFF
                        },
                        14.,
                        if self.pane().show_hidden {
                            theme::ACCENT
                        } else {
                            theme::MUTED
                        },
                    ))
                    .child(if self.pane().show_hidden {
                        "Hidden shown"
                    } else {
                        "Hidden"
                    }),
            )
            .child(
                ui::icon_button("refresh", icons::ROTATE_CW, false)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx))),
            )
            .child(div().flex_1())
            .when(self.recycle_view(), |bar| {
                bar.child(
                    div()
                        .id("empty-recycle")
                        .h(px(28.))
                        .px_2()
                        .rounded(px(theme::RADIUS_SM))
                        .border_1()
                        .border_color(rgba((theme::ROSE << 8) | 0x55))
                        .bg(rgba((theme::ROSE << 8) | 0x12))
                        .flex()
                        .items_center()
                        .gap_1()
                        .cursor_pointer()
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::ROSE))
                        .hover(|style| style.bg(rgba((theme::ROSE << 8) | 0x22)))
                        .active(|style| style.opacity(0.8))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.request_empty_recycle(cx)
                        }))
                        .child(icons::icon(icons::TRASH_2, 13., theme::ROSE))
                        .child("Empty Recycle Bin"),
                )
            })
            .child(
                ui::icon_button("preview-toggle", icons::EYE, self.preview_open).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.toggle_preview(cx);
                    }),
                ),
            )
            .child(
                ui::icon_button("split-toggle", icons::PANEL_RIGHT, self.panes.len() > 1)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.toggle_split(cx);
                    })),
            )
            .child(
                div()
                    .id("shelf-toggle")
                    .h(px(28.))
                    .px_2()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .text_size(px(theme::FONT_UI))
                    .font_weight(FontWeight::MEDIUM)
                    .when(self.shelf_open, |button| {
                        button
                            .bg(rgba(theme::ACCENT_WASH))
                            .text_color(rgb(theme::ACCENT))
                    })
                    .when(!self.shelf_open, |button| {
                        button
                            .text_color(rgb(theme::MUTED))
                            .hover(|style| style.bg(rgba(theme::HOVER)))
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.toggle_shelf(cx);
                    }))
                    .child(icons::icon(icons::ARCHIVE, 14., theme::MUTED))
                    .child(format!("Shelf {}", self.settings.shelf.len())),
            )
            .child(
                ui::icon_button("details-toggle", icons::PANEL_RIGHT, self.details_open).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.details_open = !this.details_open;
                        cx.notify();
                    }),
                ),
            )
    }
}

fn view_tab(index: usize, mode: ViewMode, active: bool) -> Stateful<Div> {
    div()
        .id(("view-tab", index))
        .h(px(26.))
        .px_2()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .when(active, |button| button.bg(rgb(theme::ACCENT)))
        .when(!active, |button| {
            button.hover(|style| style.bg(rgba(theme::HOVER)))
        })
        .active(|style| style.opacity(0.85))
        .child(icons::icon(
            ui::view_icon(mode),
            15.,
            if active {
                theme::ON_ACCENT
            } else {
                theme::MUTED
            },
        ))
}
