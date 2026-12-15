//! The View popover: layout, hidden files, details pane and refresh.

use gpui::{
    ClickEvent, Context, Div, ParentElement, Stateful, StatefulInteractiveElement, Styled,
    anchored, div, millis, point, prelude::*, px, rgb, rgba,
};

use crate::app::ExplorerApp;
use crate::icons;
use crate::state::ViewMode;
use crate::theme;

#[derive(Clone, Copy)]
enum ViewAction {
    Grid,
    List,
    Hidden,
    Details,
    Refresh,
}

impl ExplorerApp {
    pub(crate) fn view_menu_button(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("view-menu-open")
            .size(px(28.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|style| style.bg(rgba(theme::HOVER)))
            .active(|style| style.opacity(0.8))
            .transitions(|transitions| transitions.bg(millis(theme::MOTION_FAST)))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                let position = event.position();
                this.view_menu_pos = (f32::from(position.x), f32::from(position.y));
                this.view_menu_open = !this.view_menu_open;
                cx.notify();
            }))
            .child(icons::icon(icons::CHEVRON_DOWN, 13., theme::MUTED))
    }

    fn view_menu_item(
        &mut self,
        label: &'static str,
        icon: &'static [u8],
        checked: bool,
        action: ViewAction,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(("view-item", action as usize))
            .h(px(32.))
            .px_2()
            .rounded(px(theme::RADIUS_SM))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_size(px(theme::FONT_UI))
            .text_color(rgb(theme::TEXT_SOFT))
            .hover(|style| style.bg(rgba(theme::HOVER)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.run_view_action(action, cx);
            }))
            .child(icons::icon(icon, 14., theme::MUTED))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .when(checked, |item| {
                item.child(icons::icon(icons::CHECK, 12., theme::ACCENT))
            })
    }

    fn run_view_action(&mut self, action: ViewAction, cx: &mut Context<Self>) {
        self.view_menu_open = false;
        match action {
            ViewAction::Grid => self.view = ViewMode::Grid,
            ViewAction::List => self.view = ViewMode::List,
            ViewAction::Hidden => {
                self.show_hidden = !self.show_hidden;
                self.refresh_visible();
            }
            ViewAction::Details => self.details_open = !self.details_open,
            ViewAction::Refresh => self.refresh(cx),
        }
        cx.notify();
    }

    pub(crate) fn view_menu(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .w(px(210.))
            .p_1()
            .rounded(px(theme::RADIUS_LG))
            .border_1()
            .border_color(rgba(theme::BORDER_STRONG))
            .bg(rgb(theme::POPOVER))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(self.view_menu_item(
                "Grid",
                icons::LAYOUT_GRID,
                self.view == ViewMode::Grid,
                ViewAction::Grid,
                cx,
            ))
            .child(self.view_menu_item(
                "List",
                icons::LIST,
                self.view == ViewMode::List,
                ViewAction::List,
                cx,
            ))
            .child(div().my_1().h(px(1.)).bg(rgba(theme::BORDER_SOFT)))
            .child(self.view_menu_item(
                "Show hidden",
                icons::EYE,
                self.show_hidden,
                ViewAction::Hidden,
                cx,
            ))
            .child(self.view_menu_item(
                "Details pane",
                icons::PANEL_RIGHT,
                self.details_open,
                ViewAction::Details,
                cx,
            ))
            .child(div().my_1().h(px(1.)).bg(rgba(theme::BORDER_SOFT)))
            .child(self.view_menu_item(
                "Refresh",
                icons::ROTATE_CW,
                false,
                ViewAction::Refresh,
                cx,
            ))
    }

    pub(crate) fn view_overlay(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .child(
                div()
                    .id("view-scrim")
                    .absolute()
                    .top(px(0.))
                    .left(px(0.))
                    .size_full()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.view_menu_open = false;
                        cx.notify();
                    })),
            )
            .child(
                anchored()
                    .position(point(
                        px(self.view_menu_pos.0),
                        px(self.view_menu_pos.1 + 32.),
                    ))
                    .snap_to_window()
                    .child(self.view_menu(cx)),
            )
    }
}
