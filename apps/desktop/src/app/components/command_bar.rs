//! Toolbar: sort, view mode, hidden files, refresh and details.
//!
//! The bar folds itself when the pane gets narrow (dual pane or a small
//! window): the five view buttons become one view menu button, labels drop
//! off the toggles, and in a very narrow pane the hidden-files toggle and
//! refresh move into the view menu so nothing is pushed past the edge.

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
        let compact = self.compact_pane();
        let tight = self.tight_pane();
        let ultra = self.pane_width() < 400.;
        let sort_icon = if self.pane().sort_dir > 0 {
            icons::CHEVRON_DOWN
        } else {
            icons::CHEVRON_RIGHT
        };
        let mut bar = div()
            .h(px(theme::COMMAND_BAR_H))
            .flex_none()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap_1()
            .px(px(if tight { 2. } else { 3. }))
            .pb_1()
            .child(
                div()
                    .id("sort-pill")
                    .h(px(30.))
                    .px(px(if compact { 2. } else { 3. }))
                    .flex_none()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgba(theme::hover_strong())))
                    .active(|style| style.opacity(0.8))
                    .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                        let position = event.position();
                        this.sort_menu_pos = (f32::from(position.x), f32::from(position.y));
                        this.sort_menu_open = !this.sort_menu_open;
                        cx.notify();
                    }))
                    .tooltip(ui::tooltip("Sort by name, date, type or size"))
                    .child(icons::icon(icons::ARROW_UP_DOWN, 14., theme::muted()))
                    .when(!tight, |pill| {
                        pill.child(
                            div()
                                .text_size(px(theme::FONT_UI))
                                .text_color(rgb(theme::text_soft()))
                                .child(self.sort_label()),
                        )
                    })
                    .child(icons::icon(sort_icon, 12., theme::faint())),
            );
        if !compact {
            let mut switcher = div()
                .flex()
                .flex_none()
                .items_center()
                .p(px(2.))
                .rounded_full()
                .border_1()
                .border_color(rgba(theme::border()))
                .bg(rgb(theme::raised()));
            for (index, mode) in ViewMode::ALL.into_iter().enumerate() {
                switcher =
                    switcher.child(view_tab(index, mode, self.pane().view == mode).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_view(mode);
                            cx.notify();
                        }),
                    ));
            }
            bar = bar.child(switcher);
        }
        bar = bar.child(self.view_menu_button(cx));
        if !compact {
            bar = bar.child(ui::divider());
        }
        if !tight {
            let hidden = self.pane().show_hidden;
            let mut toggle = div()
                .id("toggle-hidden")
                .h(px(28.))
                .flex_none()
                .when(compact, |button| button.w(px(28.)).rounded_full())
                .when(!compact, |button| button.px_2().rounded_full())
                .flex()
                .items_center()
                .justify_center()
                .gap_1()
                .cursor_pointer()
                .text_size(px(theme::FONT_UI))
                .font_weight(FontWeight::MEDIUM)
                .when(hidden, |button| {
                    button
                        .bg(rgba(theme::accent_wash()))
                        .text_color(rgb(theme::accent()))
                })
                .when(!hidden, |button| {
                    button
                        .text_color(rgb(theme::muted()))
                        .hover(|style| style.bg(rgba(theme::hover())))
                })
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    let hidden = this.pane().show_hidden;
                    this.pane_mut().show_hidden = !hidden;
                    this.refresh_visible();
                    this.remember_layout();
                    cx.notify();
                }))
                .tooltip(ui::tooltip(if hidden {
                    "Hide hidden files"
                } else {
                    "Show hidden files"
                }))
                .child(icons::icon(
                    if hidden { icons::EYE } else { icons::EYE_OFF },
                    14.,
                    if hidden {
                        theme::accent()
                    } else {
                        theme::muted()
                    },
                ));
            if !compact {
                toggle = toggle.child(if hidden { "Hidden shown" } else { "Hidden" });
            }
            bar = bar.child(toggle);
        }
        if !ultra {
            bar = bar
                .child(
                    ui::icon_button("refresh", icons::ROTATE_CW, false)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx)))
                        .tooltip(ui::tooltip("Refresh · F5")),
                )
                .child(
                    ui::icon_button("quick-search", icons::SEARCH, self.quick_search.is_some())
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.open_quick_search(cx)),
                        )
                        .tooltip(ui::tooltip("Search everything · Alt Space")),
                );
        }
        bar =
            bar.child(div().flex_1().min_w_0())
                .when(self.recycle_view(), |bar| {
                    bar.child(
                        div()
                            .id("empty-recycle")
                            .h(px(28.))
                            .px_2()
                            .flex_none()
                            .rounded(px(theme::RADIUS_SM))
                            .border_1()
                            .border_color(rgba((theme::rose() << 8) | 0x55))
                            .bg(rgba((theme::rose() << 8) | 0x12))
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::rose()))
                            .hover(|style| style.bg(rgba((theme::rose() << 8) | 0x22)))
                            .active(|style| style.opacity(0.8))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.request_empty_recycle(cx)
                            }))
                            .child(icons::icon(icons::TRASH_2, 13., theme::rose()))
                            .when(!compact, |button| button.child("Empty Recycle Bin")),
                    )
                })
                .child(
                    ui::icon_button("preview-toggle", icons::EYE, self.preview_open)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.toggle_preview(cx);
                        }))
                        .tooltip(ui::tooltip("Preview pane · Ctrl Shift E")),
                )
                .child(
                    ui::icon_button("split-toggle", icons::PANEL_RIGHT, self.panes.len() > 1)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.toggle_split(cx);
                        }))
                        .tooltip(ui::tooltip(if self.panes.len() > 1 {
                            "Close the second pane · Ctrl Shift B"
                        } else {
                            "Dual pane · Ctrl Shift B"
                        })),
                );
        let shelf_count = self.settings.shelf.len();
        let mut shelf = div()
            .id("shelf-toggle")
            .h(px(28.))
            .flex_none()
            .when(compact, |button| {
                button.w(px(30.)).justify_center().rounded_full()
            })
            .when(!compact, |button| button.px_2().rounded_full())
            .flex()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .text_size(px(theme::FONT_UI))
            .font_weight(FontWeight::MEDIUM)
            .when(self.shelf_open, |button| {
                button
                    .bg(rgba(theme::accent_wash()))
                    .text_color(rgb(theme::accent()))
            })
            .when(!self.shelf_open, |button| {
                button
                    .text_color(rgb(theme::muted()))
                    .hover(|style| style.bg(rgba(theme::hover())))
            })
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_shelf(cx);
            }))
            .tooltip(ui::tooltip("Shelf · Ctrl Shift A"))
            .child(icons::icon(
                icons::ARCHIVE,
                14.,
                if self.shelf_open {
                    theme::accent()
                } else {
                    theme::muted()
                },
            ));
        if compact {
            if shelf_count > 0 {
                shelf = shelf.child(
                    div()
                        .text_size(px(theme::FONT_TINY))
                        .font_features(ui::tnum())
                        .child(shelf_count.to_string()),
                );
            }
        } else {
            shelf = shelf.child(format!("Shelf {shelf_count}"));
        }
        bar = bar.child(shelf).child(
            ui::icon_button("details-toggle", icons::PANEL_RIGHT, self.details_open)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.details_open = !this.details_open;
                    cx.notify();
                }))
                .tooltip(ui::tooltip("Details panel")),
        );
        bar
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
        .when(active, |button| button.bg(rgb(theme::accent())))
        .when(!active, |button| {
            button.hover(|style| style.bg(rgba(theme::hover())))
        })
        .active(|style| style.opacity(0.85))
        .child(icons::icon(
            ui::view_icon(mode),
            15.,
            if active {
                theme::on_accent()
            } else {
                theme::muted()
            },
        ))
}
