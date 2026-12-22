//! Browser-style tab strip with the Kestrel brand, pinned and named tabs,
//! drag-out windows and the command trigger.

use gpui::{
    ClickEvent, Context, Div, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled,
    div, prelude::*, px, rgb, rgba,
};

use super::tabs::tab_menu_state;
use crate::app::{ExplorerApp, TabDrag};
use crate::icons;
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn tab_strip(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let active = self.pane().active;
        let count = self.pane().tabs.len();
        let window_width = self.window_width;
        let narrow = window_width < 1040.;
        let tiny = window_width < 860.;
        let title_width = if window_width < 1120. { 104. } else { 160. };
        let mut row = div()
            .id("tab-strip")
            .h(px(theme::TAB_STRIP_H))
            .flex_none()
            .flex()
            .items_center()
            .bg(rgb(theme::window()))
            .gap_3()
            .px_3()
            .border_b_1()
            .border_color(rgba(theme::border_soft()))
            .min_w_0()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_none()
                    .child(icons::icon(icons::RUSTEX, 30., theme::accent()))
                    .when(window_width >= 1080., |brand| {
                        brand.child(
                            div()
                                .font_family(theme::DISPLAY_FONT)
                                .text_size(px(theme::FONT_HEADLINE))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme::text()))
                                .child("RustEx"),
                        )
                    }),
            );

        let mut tabs = div()
            .id("tab-row")
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap_1()
            .p(px(3.))
            .rounded_full()
            .bg(rgba(theme::hover()));

        for index in 0..count {
            let is_active = index == active;
            let tab_data = self.pane().tabs[index].clone();
            let title = tab_data.display_title();
            let pinned = tab_data.pinned;
            let editing = self
                .tab_name_edit
                .as_ref()
                .filter(|(slot, _)| *slot == index)
                .map(|(_, draft)| draft.clone());
            let group: SharedString = format!("tab-{index}").into();
            let drag_title = title.clone();
            let tab_tip = tab_data.current_path().to_string();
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
                    rgb(theme::text())
                } else {
                    rgb(theme::muted())
                })
                .when(is_active, |tab| {
                    tab.bg(rgb(theme::raised()))
                        .border_1()
                        .border_color(rgba(theme::border_strong()))
                })
                .when(!is_active, |tab| {
                    tab.hover(|style| {
                        style
                            .bg(rgba(theme::hover()))
                            .text_color(rgb(theme::text_soft()))
                    })
                })
                .active(|style| style.opacity(0.85))
                .tooltip(ui::tooltip(tab_tip))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        let x = f32::from(event.position.x);
                        let y = f32::from(event.position.y);
                        this.tab_drag = Some(TabDrag {
                            index,
                            title: drag_title.clone(),
                            start: (x, y),
                            pointer: (x, y),
                        });
                        cx.notify();
                    }),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.activate_tab(index, cx);
                }))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        this.close_tab(index, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.tab_drag = None;
                        this.tab_menu = Some(tab_menu_state(
                            f32::from(event.position.x),
                            f32::from(event.position.y),
                            index,
                        ));
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(icons::icon(
                    if pinned { icons::PIN } else { icons::FOLDER },
                    14.,
                    if is_active {
                        theme::accent()
                    } else {
                        theme::faint()
                    },
                ));

            tab = match editing {
                Some(draft) => tab
                    .child(
                        div()
                            .max_w(px(title_width))
                            .truncate()
                            .text_color(rgb(theme::text()))
                            .child(draft),
                    )
                    .child(div().w(px(1.)).h(px(14.)).bg(rgb(theme::accent_soft()))),
                None => tab
                    .child(div().max_w(px(title_width)).truncate().child(title)),
            };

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
                        .hover(|style| style.bg(rgba(theme::hover_strong())))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.close_tab(index, cx);
                        }))
                        .tooltip(ui::tooltip("Close tab"))
                        .child(icons::icon(icons::X, 11., theme::muted())),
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
                .hover(|style| style.bg(rgba(theme::hover_strong())))
                .active(|style| style.opacity(0.7))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.new_tab(cx)))
                .tooltip(ui::tooltip("New tab · Ctrl T"))
                .child(icons::icon(icons::PLUS, 14., theme::muted())),
        );

        let ghost = self.tab_drag.clone();
        let weak_move = cx.weak_entity();
        let weak_up = cx.weak_entity();

        row = row
            .child(tabs)
            .child(div().flex_1().min_w_0())
            .child(
                div()
                    .id("sessions-open")
                    .h(px(30.))
                    .when(narrow, |button| {
                        button.w(px(30.)).px_0().justify_center()
                    })
                    .when(!narrow, |button| button.px_3().gap_1())
                    .flex_none()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .border_1()
                    .border_color(rgba(theme::border()))
                    .bg(rgb(theme::raised()))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::raised_hover())))
                    .active(|style| style.opacity(0.8))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.sessions_open = !this.sessions_open;
                        this.session_name.clear();
                        cx.notify();
                    }))
                    .tooltip(ui::tooltip("Saved sessions · Ctrl Shift S"))
                    .child(icons::icon(icons::ARCHIVE, 13., theme::muted()))
                    .when(!narrow, |button| {
                        button.child(
                            div()
                                .text_size(px(theme::FONT_UI))
                                .text_color(rgb(theme::text_soft()))
                                .child(crate::i18n::t("chrome-sessions")),
                        )
                    }),
            )
            .child(
                div()
                    .id("theme-toggle")
                    .size(px(30.))
                    .flex_none()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(rgba(theme::border()))
                    .bg(rgb(theme::raised()))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::raised_hover())))
                    .active(|style| style.opacity(0.8))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let accent = theme::accent_name();
                        let mode = if theme::is_dark() { "light" } else { "dark" };
                        this.set_theme(mode, accent, cx);
                    }))
                    .tooltip(ui::tooltip(if theme::is_dark() {
                        "Light mode"
                    } else {
                        "Dark mode"
                    }))
                    .child(icons::icon(
                        if theme::is_dark() {
                            icons::SUN
                        } else {
                            icons::MOON
                        },
                        15.,
                        theme::muted(),
                    )),
            )
            .child(
                div()
                    .id("palette-open")
                    .h(px(30.))
                    .when(tiny, |button| {
                        button.w(px(30.)).px_0().justify_center()
                    })
                    .when(!tiny, |button| button.px_3().gap_1())
                    .flex_none()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .border_1()
                    .border_color(rgba(theme::border()))
                    .bg(rgb(theme::raised()))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::raised_hover())))
                    .active(|style| style.opacity(0.8))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.palette_open = true;
                        this.palette_query.clear();
                        this.palette_active = 0;
                        cx.notify();
                    }))
                    .tooltip(ui::tooltip("Command palette · Ctrl K"))
                    .child(icons::icon(icons::COMMAND, 13., theme::accent()))
                    .when(!tiny, |button| {
                        button
                            .child(
                                div()
                                    .text_size(px(theme::FONT_UI))
                                    .text_color(rgb(theme::text_soft()))
                                    .child(crate::i18n::t("chrome-command")),
                            )
                            .child(ui::kbd("Ctrl K"))
                    }),
            )
            .on_mouse_move_all(move |event: &MouseMoveEvent, _phase, _hitbox, _window, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                let x = f32::from(event.position.x);
                let y = f32::from(event.position.y);
                weak_move
                    .update(cx, |this, cx| this.on_tab_drag_move(x, y, cx))
                    .ok();
            })
            .on_mouse_up_all(move |_event: &MouseUpEvent, _phase, _hitbox, _window, cx| {
                weak_up
                    .update(cx, |this, cx| this.finish_tab_drag(cx))
                    .ok();
            });

        if let Some(drag) = ghost {
            row = row.child(
                div()
                    .absolute()
                    .left(px(drag.pointer.0 - 60.))
                    .top(px(drag.pointer.1 - 14.))
                    .h(px(28.))
                    .px_3()
                    .rounded_full()
                    .border_1()
                    .border_color(rgba(theme::accent_alpha(0x66)))
                    .bg(rgb(theme::popover()))
                    .shadow_lg()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::text_soft()))
                    .child(icons::icon(icons::FOLDER, 13., theme::accent()))
                    .child(drag.title.clone())
                    .child(
                        div()
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::faint()))
                            .child("drag out for a window"),
                    ),
            );
        }
        row
    }
}
