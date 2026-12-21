//! The sort popover anchored under the toolbar.

use gpui::{
    ClickEvent, Context, Div, ParentElement, Stateful, Styled, anchored, div, point, prelude::*,
    px, rgb, rgba,
};

use crate::app::ExplorerApp;
use crate::icons;
use crate::state::SortKey;
use crate::theme;

impl ExplorerApp {
    pub(crate) fn sort_menu_item(
        &mut self,
        key: SortKey,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.pane().sort_key == key;
        let arrow = if active {
            if self.pane().sort_dir > 0 {
                icons::CHEVRON_UP
            } else {
                icons::CHEVRON_DOWN
            }
        } else {
            icons::CHEVRON_RIGHT
        };
        div()
            .id(("sort-item", key as usize))
            .h(px(32.))
            .px_2()
            .rounded(px(theme::RADIUS_SM))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_size(px(theme::FONT_UI))
            .text_color(if active {
                rgb(theme::text())
            } else {
                rgb(theme::text_soft())
            })
            .when(active, |item| item.bg(rgba(theme::accent_wash())))
            .when(!active, |item| {
                item.hover(|style| style.bg(rgba(theme::hover())))
            })
            .active(|style| style.opacity(0.8))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.choose_sort(key, cx);
            }))
            .child(icons::icon(
                arrow,
                12.,
                if active {
                    theme::accent_soft()
                } else {
                    theme::faint()
                },
            ))
            .child(label)
    }

    pub(crate) fn sort_menu(&mut self, cx: &mut Context<Self>) -> Div {
        let direction_icon = if self.pane().sort_dir > 0 {
            icons::CHEVRON_UP
        } else {
            icons::CHEVRON_DOWN
        };
        let direction_label = if self.pane().sort_dir > 0 {
            "Ascending"
        } else {
            "Descending"
        };
        div()
            .w(px(220.))
            .p_1()
            .rounded(px(theme::RADIUS_LG))
            .border_1()
            .border_color(rgba(theme::border_strong()))
            .bg(rgb(theme::popover()))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(self.sort_menu_item(SortKey::Name, "Name", cx))
            .child(self.sort_menu_item(SortKey::Modified, "Date modified", cx))
            .child(self.sort_menu_item(SortKey::Type, "Type", cx))
            .child(self.sort_menu_item(SortKey::Size, "Size", cx))
            .child(div().my_1().h(px(1.)).bg(rgba(theme::border_soft())))
            .child(self.sort_menu_item(SortKey::Created, "Date created", cx))
            .child(self.sort_menu_item(SortKey::Accessed, "Date accessed", cx))
            .child(self.sort_menu_item(SortKey::Extension, "Extension", cx))
            .child(self.sort_menu_item(SortKey::Path, "Path", cx))
            .child(div().my_1().h(px(1.)).bg(rgba(theme::border_soft())))
            .child(
                div()
                    .id("sort-direction")
                    .h(px(32.))
                    .px_2()
                    .rounded(px(theme::RADIUS_SM))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::text_soft()))
                    .hover(|style| style.bg(rgba(theme::hover())))
                    .active(|style| style.opacity(0.8))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let dir = this.pane().sort_dir;
                        this.pane_mut().sort_dir = -dir;
                        this.sort_menu_open = false;
                        this.refresh_visible();
                        cx.notify();
                    }))
                    .child(icons::icon(direction_icon, 12., theme::faint()))
                    .child(direction_label),
            )
    }

    pub(crate) fn sort_overlay(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .child(
                div()
                    .id("sort-scrim")
                    .absolute()
                    .top(px(0.))
                    .left(px(0.))
                    .size_full()
                    .occlude()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.sort_menu_open = false;
                        cx.notify();
                    })),
            )
            .child(
                anchored()
                    .position(point(
                        px(self.sort_menu_pos.0),
                        px(self.sort_menu_pos.1 + 32.),
                    ))
                    .snap_to_window()
                    .child(self.sort_menu(cx)),
            )
    }

    pub(crate) fn begin_path_edit(&mut self, cx: &mut Context<Self>) {
        let path = self.current_path();
        let pane = self.pane_mut();
        pane.path_editing = true;
        pane.path_selected = true;
        pane.path_draft = path;
        pane.filter_editing = false;
        cx.notify();
    }

    pub(crate) fn commit_path(&mut self, cx: &mut Context<Self>) {
        let value = self.pane().path_draft.trim().to_string();
        let pane = self.pane_mut();
        pane.path_editing = false;
        pane.path_selected = false;
        if value.is_empty() {
            cx.notify();
        } else {
            self.navigate(value, cx);
        }
    }
}
