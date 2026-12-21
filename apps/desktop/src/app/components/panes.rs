//! The explorer workspace: one or two panes side by side, and the pane
//! compare report that lists what differs between the two folders.

use gpui::{
    ClickEvent, Context, DispatchPhase, Div, FontWeight, MouseButton, MouseDownEvent,
    ParentElement, Stateful, StatefulInteractiveElement, Styled, div, prelude::*, px, rgb,
    rgba,
};

use crate::app::{AppPage, ExplorerApp};
use crate::icons;
use crate::state::{Pane, Tab, compare_listings};
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_open = !self.preview_open;
        cx.notify();
    }

    pub(crate) fn toggle_shelf(&mut self, cx: &mut Context<Self>) {
        self.shelf_open = !self.shelf_open;
        cx.notify();
    }

    /// Render one pane's address bar, toolbar, banner, file view and side
    /// panels. Rendering a pane makes it the focus target for the components
    /// below it; a click inside it also moves focus there first.
    fn explorer_pane(&mut self, index: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let previous = self.active_pane;
        let focused = previous == index;
        self.active_pane = index;
        let show_details = self.details_open && focused;
        let show_preview = self.preview_open;
        let preview_bottom = self.settings.preview_bottom;
        let side_preview = show_preview && !preview_bottom;
        let bottom_preview = show_preview && preview_bottom;
        let mut pane = div()
            .id(("explorer-pane", index))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .when(index > 0, |pane| {
                pane.border_l_1().border_color(rgba(theme::border_soft()))
            })
            .on_mouse_down_all({
                let weak = cx.weak_entity();
                move |event: &MouseDownEvent, phase, _hitbox, _window, cx| {
                    // Capture phase: focus this pane before its rows and
                    // buttons see the same click.
                    if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                        return;
                    }
                    weak.update(cx, |this, cx| {
                        if this.page != AppPage::Explorer {
                            this.page = AppPage::Explorer;
                            this.remember_tab_page(AppPage::Explorer);
                        }
                        this.set_active_pane(index, cx);
                    })
                    .ok();
                }
            })
            .child(self.address_bar(cx))
            .child(self.command_bar(cx))
            .when_some(self.archive_banner(), |pane, banner| pane.child(banner))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(preview_bottom, |container| container.flex_col())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .flex()
                            .child(self.file_pane(cx))
                            .when(side_preview, |row| row.child(self.preview_pane(cx))),
                    )
                    .when(bottom_preview, |container| {
                        container.child(self.preview_pane(cx))
                    })
                    .when(show_details, |row| row.child(self.details_panel(cx))),
            );
        if index > 0 {
            pane = pane.child(
                div()
                    .absolute()
                    .top(px(0.))
                    .left(px(0.))
                    .bottom(px(0.))
                    .w(px(1.))
                    .bg(rgba(theme::border())),
            );
        }
        self.active_pane = previous;
        pane
    }

    pub(crate) fn explorer_workspace(&mut self, cx: &mut Context<Self>) -> Div {
        let count = self.panes.len();
        let mut row = div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .child(self.explorer_pane(0, cx));
        if count > 1 {
            row = row.child(self.explorer_pane(1, cx));
        }
        if self.install_monitor_pick.is_some() {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(self.install_monitor_pick_bar(cx))
                .child(row)
        } else {
            row
        }
    }

    /// Split the window into two panes, or fold them back into one. The new
    /// pane opens at the folder the focused one is showing.
    pub(crate) fn toggle_split(&mut self, cx: &mut Context<Self>) {
        if self.panes.len() > 1 {
            self.panes.truncate(1);
            self.active_pane = 0;
            self.compare = None;
        } else {
            let path = self.current_path();
            let mut tab = Tab::new(path);
            let _ = tab.load();
            let source = &self.panes[0];
            let mut second = Pane::new(tab);
            second.view = source.view;
            second.sort_key = source.sort_key;
            second.sort_dir = source.sort_dir;
            second.group_by = source.group_by;
            second.show_hidden = source.show_hidden;
            second.rebuild();
            self.panes.push(second);
            self.active_pane = 1;
            self.notice = Some("Dual pane on · Ctrl+Shift+B switches pane".to_string());
        }
        cx.notify();
    }

    pub(crate) fn set_active_pane(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.panes.len() && self.active_pane != index {
            self.active_pane = index;
            cx.notify();
        }
    }

    /// Build the compare report from the two panes' current folders.
    pub(crate) fn open_pane_compare(&mut self, cx: &mut Context<Self>) {
        if self.panes.len() < 2 {
            self.toggle_split(cx);
        }
        let left = self.panes[0].visible.clone();
        let right = self.panes[1].visible.clone();
        let rows = compare_listings(&left, &right);
        let differs = rows
            .iter()
            .filter(|row| !matches!(row.kind, crate::state::CompareKind::Same))
            .count();
        self.compare = Some(rows);
        self.notice = Some(format!(
            "{} versus {}: {differs} difference(s)",
            self.panes[0].current_path(),
            self.panes[1].current_path()
        ));
        cx.notify();
    }

    fn close_compare(&mut self, cx: &mut Context<Self>) {
        self.compare = None;
        cx.notify();
    }

    /// Reveal an entry from the compare report in the pane that holds it.
    fn reveal_compared(&mut self, pane_index: usize, entry: dfe_core::EntryInfo, cx: &mut Context<Self>) {
        self.compare = None;
        self.active_pane = pane_index.min(self.panes.len().saturating_sub(1));
        self.page = AppPage::Explorer;
        self.remember_tab_page(AppPage::Explorer);
        if entry.kind == dfe_core::EntryKind::Directory {
            self.navigate(entry.path, cx);
        } else {
            let parent = std::path::Path::new(&entry.path)
                .parent()
                .map(|parent| parent.to_string_lossy().to_string())
                .unwrap_or_else(|| self.current_path());
            self.navigate(parent, cx);
            let pane = self.pane_mut();
            pane.selection = vec![entry.path.clone()];
            pane.anchor = None;
            self.refresh_visible();
        }
        cx.notify();
    }

    pub(crate) fn compare_modal(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(rows) = self.compare.clone() else {
            return div().id("compare-empty");
        };
        let left_path = self.panes[0].current_path();
        let right_path = self
            .panes
            .get(1)
            .map(|pane| pane.current_path())
            .unwrap_or_default();
        let differs = rows
            .iter()
            .filter(|row| !matches!(row.kind, crate::state::CompareKind::Same))
            .count();
        let mut list = div()
            .id("compare-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scrollbar_width(px(8.))
            .flex()
            .flex_col()
            .gap_0p5();
        for (index, row) in rows.iter().enumerate() {
            let (label, color) = match &row.kind {
                crate::state::CompareKind::LeftOnly => ("Only in left", theme::rose()),
                crate::state::CompareKind::RightOnly => ("Only in right", theme::orange()),
                crate::state::CompareKind::Different(reason) => {
                    (reason.as_str(), theme::accent())
                }
                crate::state::CompareKind::Same => ("Same", theme::emerald()),
            };
            let left = row.left.clone();
            let right = row.right.clone();
            let same = matches!(row.kind, crate::state::CompareKind::Same);
            let mut item = div()
                .id(("compare-row", index))
                .h(px(34.))
                .px_2()
                .rounded(px(theme::RADIUS_SM))
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::text_soft()))
                .when(same, |item| item.opacity(0.65))
                .hover(|style| style.bg(rgba(theme::hover())))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(entry) = right.clone() {
                        let pane = if this.panes.len() > 1 { 1 } else { 0 };
                        this.reveal_compared(pane, entry, cx);
                    } else if let Some(entry) = left.clone() {
                        this.reveal_compared(0, entry, cx);
                    }
                }))
                .child(
                    div()
                        .w(px(8.))
                        .h(px(8.))
                        .rounded_full()
                        .flex_none()
                        .bg(rgb(color)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(row.name.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(color))
                        .child(label.to_string()),
                );
            if let (Some(left), Some(right)) = (&row.left, &row.right) {
                if left.size != right.size {
                    item = item.child(
                        div()
                            .flex_none()
                            .font_features(ui::tnum())
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::faint()))
                            .child(format!(
                                "{} / {}",
                                crate::state::format_bytes(left.size),
                                crate::state::format_bytes(right.size)
                            )),
                    );
                }
            }
            list = list.child(item);
        }
        if rows.is_empty() {
            list = list.child(
                div()
                    .py_8()
                    .flex()
                    .justify_center()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::faint()))
                    .child("Both folders are empty"),
            );
        }

        div()
            .id("compare-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme::scrim()))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_compare(cx)))
            .child(
                div()
                    .id("compare-panel")
                    .w(px((self.window_width - 64.).min(680.)))
                    .h(px((self.window_height - 96.).min(560.)))
                    .rounded(px(theme::RADIUS_XL))
                    .border_1()
                    .border_color(rgba(theme::border_strong()))
                    .bg(rgb(theme::popover()))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                    .child(
                        div()
                            .h(px(52.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_4()
                            .border_b_1()
                            .border_color(rgba(theme::border_soft()))
                            .child(icons::icon(icons::LIST, 16., theme::accent()))
                            .child(
                                div()
                                    .font_family(theme::DISPLAY_FONT)
                                    .text_size(px(theme::FONT_HEADLINE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::text()))
                                    .child("Compare panes"),
                            )
                            .child(ui::badge(format!("{differs} different")))
                            .child(div().flex_1())
                            .child(
                                div()
                                    .id("compare-close")
                                    .size(px(26.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgba(theme::hover_strong())))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.close_compare(cx)
                                    }))
                                    .tooltip(ui::tooltip("Close compare"))
                                    .child(icons::icon(icons::X, 13., theme::muted())),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .gap_2()
                            .px_4()
                            .py_2()
                            .border_b_1()
                            .border_color(rgba(theme::border_soft()))
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::muted()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(theme::MONO_FONT)
                                    .child(format!("L  {left_path}")),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(theme::MONO_FONT)
                                    .child(format!("R  {right_path}")),
                            ),
                    )
                    .child(div().flex_1().min_h_0().p_2().flex().flex_col().child(list))
                    .child(
                        div()
                            .h(px(34.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_4()
                            .border_t_1()
                            .border_color(rgba(theme::border_soft()))
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::faint()))
                            .child("Click a row to jump to it in its pane")
                            .child(div().flex_1())
                            .child(format!("{} names", rows.len())),
                    ),
            )
    }
}
