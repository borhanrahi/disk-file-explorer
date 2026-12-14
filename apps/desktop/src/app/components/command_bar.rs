//! Toolbar: sort, view mode, hidden files, refresh and details.

use gpui::{
    ClickEvent, Context, Div, ParentElement, StatefulInteractiveElement,
    Styled, div, prelude::*, px, rgb, rgba,
};

use crate::app::ExplorerApp;
use crate::icons;
use crate::state::ViewMode;
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn command_bar(&mut self, cx: &mut Context<Self>) -> Div {
        let sort_icon = if self.sort_dir > 0 {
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
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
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
            .child(
                div()
                    .flex()
                    .items_center()
                    .p(px(2.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgba(theme::BORDER))
                    .bg(rgb(theme::RAISED))
                    .child(
                        ui::icon_button("view-list", icons::LIST, self.view == ViewMode::List)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.view = ViewMode::List;
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::icon_button(
                            "view-grid",
                            icons::LAYOUT_GRID,
                            self.view == ViewMode::Grid,
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.view = ViewMode::Grid;
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(ui::divider())
            .child(
                ui::icon_button("toggle-hidden", icons::EYE, self.show_hidden).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.show_hidden = !this.show_hidden;
                        this.refresh_visible();
                        cx.notify();
                    }),
                ),
            )
            .child(
                ui::icon_button("refresh", icons::ROTATE_CW, false)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx))),
            )
            .child(div().flex_1())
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
