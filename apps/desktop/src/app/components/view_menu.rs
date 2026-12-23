//! The View popover: layout, grouping, hidden files, panes and refresh.

use gpui::{
    ClickEvent, Context, Div, ParentElement, Stateful, StatefulInteractiveElement, Styled,
    anchored, div, point, prelude::*, px, rgb, rgba,
};

use crate::app::ExplorerApp;
use crate::icons;
use crate::state::{Column, GroupBy, ViewMode};
use crate::{theme, ui};

#[derive(Clone, Copy)]
enum ViewAction {
    View(ViewMode),
    Group(GroupBy),
    Column(Column),
    Hidden,
    Details,
    Split,
    Compare,
    Preview,
    Shelf,
    Refresh,
}

impl ExplorerApp {
    pub(crate) fn view_menu_button(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        // Narrow panes swap the five view buttons for this one control, which
        // then carries the current view's icon so the mode stays readable.
        let compact = self.compact_pane();
        let icon = ui::view_icon(self.pane().view);
        let view_label = self.pane().view.label();
        div()
            .id("view-menu-open")
            .flex_none()
            .when(compact, |button| {
                button
                    .h(px(28.))
                    .px_2()
                    .rounded_full()
                    .border_1()
                    .border_color(rgba(theme::border()))
                    .bg(rgb(theme::raised()))
                    .gap_1()
                    .hover(|style| style.bg(rgb(theme::raised_hover())))
            })
            .when(!compact, |button| {
                button
                    .size(px(28.))
                    .rounded_full()
                    .hover(|style| style.bg(rgba(theme::hover())))
            })
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .active(|style| style.opacity(0.8))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                let position = event.position();
                this.view_menu_pos = (f32::from(position.x), f32::from(position.y));
                this.view_menu_open = !this.view_menu_open;
                this.view_group_open = false;
                cx.notify();
            }))
            .tooltip(ui::tooltip(format!(
                "Views, grouping and panes · {view_label}"
            )))
            .when(compact, |button| {
                button.child(icons::icon(icon, 14., theme::muted()))
            })
            .child(icons::icon(icons::CHEVRON_DOWN, 13., theme::muted()))
    }

    fn view_menu_item(
        &mut self,
        label: impl Into<String>,
        icon: &'static [u8],
        checked: bool,
        action: ViewAction,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let label = label.into();
        let id = format!("view-item-{label}");
        div()
            .id(id)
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
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.run_view_action(action, cx);
            }))
            .child(icons::icon(icon, 14., theme::muted()))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .when(checked, |item| {
                item.child(icons::icon(icons::CHECK, 12., theme::accent()))
            })
    }

    fn run_view_action(&mut self, action: ViewAction, cx: &mut Context<Self>) {
        self.view_menu_open = false;
        self.view_group_open = false;
        match action {
            ViewAction::View(view) => self.set_view(view),
            ViewAction::Group(group) => {
                self.set_group(group);
                cx.notify();
            }
            ViewAction::Column(column) => {
                let pane = self.pane_mut();
                match pane
                    .detail_columns
                    .iter()
                    .position(|shown| *shown == column)
                {
                    Some(index) => {
                        pane.detail_columns.remove(index);
                    }
                    None => {
                        pane.detail_columns.push(column);
                        pane.detail_columns.sort_by_key(|shown| {
                            Column::ALL
                                .iter()
                                .position(|candidate| candidate == shown)
                                .unwrap_or(usize::MAX)
                        });
                    }
                }
                self.remember_layout();
                cx.notify();
            }
            ViewAction::Hidden => {
                let hidden = self.pane().show_hidden;
                self.pane_mut().show_hidden = !hidden;
                self.refresh_visible();
                self.remember_layout();
                cx.notify();
            }
            ViewAction::Details => self.details_open = !self.details_open,
            ViewAction::Split => self.toggle_split(cx),
            ViewAction::Compare => self.open_pane_compare(cx),
            ViewAction::Preview => {
                self.toggle_preview(cx);
            }
            ViewAction::Shelf => self.toggle_shelf(cx),
            ViewAction::Refresh => self.refresh(cx),
        }
        cx.notify();
    }

    /// The "Group by" row; its flyout is drawn next to the menu so the
    /// scrollable menu cannot clip it.
    fn view_group_row(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let group = self.pane().group_by;
        let open = self.view_group_open;
        div()
            .id("view-group")
            .h(px(32.))
            .px_2()
            .rounded(px(theme::RADIUS_SM))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_size(px(theme::FONT_UI))
            .text_color(rgb(theme::text_soft()))
            .when(open, |item| item.bg(rgba(theme::hover())))
            .hover(|style| style.bg(rgba(theme::hover())))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.view_group_open = !this.view_group_open;
                cx.notify();
                cx.stop_propagation();
            }))
            .child(icons::icon(icons::LAYOUT_GRID, 14., theme::muted()))
            .child(div().flex_1().min_w_0().truncate().child("Group by"))
            .child(
                div()
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::faint()))
                    .child(group.label()),
            )
            .child(icons::icon(icons::CHEVRON_RIGHT, 12., theme::faint()))
    }

    /// The eight grouping options, opened from the "Group by" row.
    fn view_group_flyout(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let group = self.pane().group_by;
        let mut flyout = div()
            .id("view-group-flyout")
            .absolute()
            .left(px(236.))
            .top(px(140.))
            .w(px(200.))
            .p_1()
            .rounded(px(theme::RADIUS_LG))
            .border_1()
            .border_color(rgba(theme::border_strong()))
            .bg(rgb(theme::popover()))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap_0p5()
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()));
        for option in GroupBy::ALL {
            flyout = flyout.child(self.view_menu_item(
                option.label(),
                icons::LAYOUT_GRID,
                group == option,
                ViewAction::Group(option),
                cx,
            ));
        }
        flyout
    }

    pub(crate) fn view_menu(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let view = self.pane().view;
        let columns = self.pane().detail_columns.clone();
        let hidden = self.pane().show_hidden;
        let split = self.panes.len() > 1;
        let preview = self.preview_open;
        let shelf = self.shelf_open;
        let max_height = (self.window_height - self.view_menu_pos.1 - 56.).max(220.);
        let mut menu = div()
            .id("view-menu")
            .w(px(232.))
            .max_h(px(max_height))
            .overflow_y_scroll()
            .p_1()
            .rounded(px(theme::RADIUS_LG))
            .border_1()
            .border_color(rgba(theme::border_strong()))
            .bg(rgb(theme::popover()))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap_0p5();
        for mode in ViewMode::ALL {
            menu = menu.child(self.view_menu_item(
                mode.label(),
                crate::ui::view_icon(mode),
                view == mode,
                ViewAction::View(mode),
                cx,
            ));
        }
        menu = menu.child(div().my_1().h(px(1.)).bg(rgba(theme::border_soft())));
        menu = menu.child(self.view_group_row(cx));
        menu = menu.child(div().my_1().h(px(1.)).bg(rgba(theme::border_soft())));
        menu = menu.child(
            div()
                .px_2()
                .pt_1()
                .text_size(px(theme::FONT_TINY))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(theme::faint()))
                .child("COLUMNS"),
        );
        for column in Column::ALL {
            let shown = columns.contains(&column);
            menu = menu.child(self.view_menu_item(
                column.title(),
                icons::LIST,
                shown,
                ViewAction::Column(column),
                cx,
            ));
        }
        menu = menu
            .child(div().my_1().h(px(1.)).bg(rgba(theme::border_soft())))
            .child(self.view_menu_item("Show hidden", icons::EYE, hidden, ViewAction::Hidden, cx))
            .child(self.view_menu_item(
                "Details pane",
                icons::PANEL_RIGHT,
                self.details_open,
                ViewAction::Details,
                cx,
            ))
            .child(self.view_menu_item(
                "Preview pane",
                icons::EYE,
                preview,
                ViewAction::Preview,
                cx,
            ))
            .child(self.view_menu_item(
                "Dual pane",
                icons::PANEL_RIGHT,
                split,
                ViewAction::Split,
                cx,
            ))
            .child(self.view_menu_item(
                "Compare panes",
                icons::LIST,
                false,
                ViewAction::Compare,
                cx,
            ))
            .child(self.view_menu_item("Shelf", icons::ARCHIVE, shelf, ViewAction::Shelf, cx))
            .child(div().my_1().h(px(1.)).bg(rgba(theme::border_soft())))
            .child(self.view_menu_item(
                "Refresh",
                icons::ROTATE_CW,
                false,
                ViewAction::Refresh,
                cx,
            ));
        menu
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
                    .occlude()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.view_menu_open = false;
                        this.view_group_open = false;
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
                    .child(
                        div()
                            .relative()
                            .child(self.view_menu(cx))
                            .when(self.view_group_open, |wrap| {
                                wrap.child(self.view_group_flyout(cx))
                            }),
                    ),
            )
    }
}
