//! Breadcrumb path bar, history controls and instant search.

use gpui::{
    ClickEvent, Context, Div, FontWeight, ParentElement, StatefulInteractiveElement, Styled, div,
    prelude::*, px, rgb, rgba,
};

use crate::app::{ExplorerApp, same_path};
use crate::icons;
use crate::state::split_path;
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn address_bar(&mut self, cx: &mut Context<Self>) -> Div {
        let path = self.current_path();
        let can_back = self.tab().index > 0;
        let can_forward = self.tab().index + 1 < self.tab().history.len();
        let can_up = self
            .tab()
            .listing
            .as_ref()
            .and_then(|listing| listing.parent.as_ref())
            .is_some();
        let match_count = self.pane().visible.len();
        let compact = self.compact_pane();
        let tight = self.tight_pane();
        let ultra = self.pane_width() < 400.;

        let mut bar = div()
            .h(px(theme::ADDRESS_BAR_H))
            .min_w_0()
            .overflow_hidden()
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .when(tight, |bar| bar.px_2())
            .when(!tight, |bar| bar.px_3())
            .child(
                ui::nav_button("nav-back", icons::ARROW_LEFT, can_back, tight)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.back(cx)))
                    .tooltip(ui::tooltip("Back · Alt Left")),
            )
            .child(
                ui::nav_button("nav-forward", icons::ARROW_RIGHT, can_forward, tight)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.forward(cx)))
                    .tooltip(ui::tooltip("Forward · Alt Right")),
            )
            .child(
                ui::nav_button("nav-up", icons::ARROW_UP, can_up, tight)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.up(cx)))
                    .tooltip(ui::tooltip("Up one folder · Alt Up")),
            );

        if self.pane().path_editing {
            let selected = self.pane().path_selected;
            bar = bar.child(
                div()
                    .id("path-edit-field")
                    .flex_1()
                    .min_w_0()
                    .h(px(theme::ADDRESS_FIELD_H))
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_3()
                    .rounded_full()
                    .border_1()
                    .border_color(rgba(theme::accent_alpha(0x66)))
                    .bg(rgba(theme::accent_alpha(0x12)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.pane_mut().path_selected = true;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::text()))
                            .when(selected, |text| {
                                text.rounded(px(theme::RADIUS_XS))
                                    .bg(rgba(theme::accent_alpha(0x33)))
                            })
                            .child(self.pane().path_draft.clone()),
                    )
                    .when(!selected, |field| {
                        field.child(div().w(px(1.)).h(px(14.)).bg(rgb(theme::accent_soft())))
                    })
                    .child(div().flex_1())
                    .child(ui::kbd("esc"))
                    .child(ui::kbd("enter")),
            );
        } else {
            let home = self
                .locations
                .iter()
                .find(|location| location.id == "home")
                .map(|location| location.path.clone());
            let at_home = home.map(|home| same_path(&path, &home)).unwrap_or(false);
            let segments = split_path(&path);
            // Narrow panes show the last few crumbs instead of squeezing the
            // whole path under the search box.
            let max_segments = if ultra {
                1
            } else if tight {
                2
            } else if compact {
                3
            } else {
                usize::MAX
            };
            let start = segments.len().saturating_sub(max_segments);
            let crumb_label_w = if ultra {
                88.
            } else if tight {
                110.
            } else if compact {
                150.
            } else {
                200.
            };
            let mut crumbs = div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .h(px(theme::ADDRESS_FIELD_H))
                .flex()
                .items_center()
                .gap_0p5()
                .px_1();

            if start > 0 {
                crumbs = crumbs
                    .child(
                        div()
                            .id("crumb-more")
                            .flex_none()
                            .px_1()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::faint()))
                            .tooltip(ui::tooltip(path.clone()))
                            .child("…"),
                    )
                    .child(icons::icon(icons::CHEVRON_RIGHT, 11., theme::faint()));
            }

            for (position, (label, full)) in segments.iter().enumerate().skip(start) {
                let last = position + 1 == segments.len();
                if position > start {
                    crumbs = crumbs.child(icons::icon(icons::CHEVRON_RIGHT, 11., theme::faint()));
                }
                let leading_icon = if position == 0 {
                    Some(if at_home {
                        icons::HOUSE
                    } else {
                        icons::HARD_DRIVE
                    })
                } else {
                    None
                };
                crumbs = crumbs.child(
                    div()
                        .id(("crumb", position))
                        .h(px(28.))
                        .px_2()
                        .rounded_full()
                        .flex()
                        .items_center()
                        .gap_1()
                        .cursor_pointer()
                        .text_size(px(theme::FONT_UI))
                        .text_color(if last {
                            rgb(theme::accent_soft())
                        } else {
                            rgb(theme::muted())
                        })
                        .when(last, |crumb| {
                            crumb
                                .bg(rgba(theme::accent_wash()))
                                .font_weight(FontWeight::MEDIUM)
                        })
                        .when(!last, |crumb| {
                            crumb.hover(|style| {
                                style
                                    .bg(rgba(theme::hover()))
                                    .text_color(rgb(theme::text_soft()))
                            })
                        })
                        .on_click(cx.listener({
                            let target = full.clone();
                            move |this, _: &ClickEvent, _, cx| {
                                // Clicking the current folder turns the path into
                                // its editable text, as Windows Explorer does.
                                if last {
                                    this.begin_path_edit(cx);
                                } else {
                                    this.navigate(target.clone(), cx);
                                }
                            }
                        }))
                        .when_some(leading_icon, |crumb, icon| {
                            crumb.child(icons::icon(
                                icon,
                                13.,
                                if last {
                                    theme::accent_soft()
                                } else {
                                    theme::muted()
                                },
                            ))
                        })
                        .child(
                            div()
                                .max_w(px(crumb_label_w))
                                .truncate()
                                .child(label.clone()),
                        ),
                );
            }

            crumbs = crumbs.child(
                div()
                    .id("crumb-edit")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.begin_path_edit(cx))),
            );

            bar = bar.child(crumbs);
        }

        let search_color = if self.pane().filter.is_empty() {
            rgb(theme::faint())
        } else {
            rgb(theme::text())
        };
        let search_text = if !self.pane().filter.is_empty() {
            self.pane().filter.clone()
        } else if tight {
            "Search".to_string()
        } else {
            format!("Search in {}", self.tab().title)
        };
        let search_width = if ultra {
            96.
        } else if tight {
            136.
        } else if compact {
            200.
        } else {
            280.
        };
        let filter_editing = self.pane().filter_editing;
        let filter_empty = self.pane().filter.is_empty();
        bar = bar.child(
            div()
                .id("search-box")
                .w(px(search_width))
                .h(px(theme::ADDRESS_FIELD_H))
                .flex_none()
                .flex()
                .items_center()
                .gap_2()
                .px(px(if tight { 2. } else { 3. }))
                .rounded_full()
                .border_1()
                .border_color(rgba(if filter_editing {
                    theme::accent_alpha(0x66)
                } else {
                    theme::border()
                }))
                .bg(if filter_editing {
                    rgba(theme::accent_alpha(0x10))
                } else {
                    rgb(theme::raised())
                })
                .hover(|style| style.bg(rgb(theme::raised_hover())))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.pane_mut().filter_editing = true;
                    cx.notify();
                }))
                .child(icons::icon(
                    icons::SEARCH,
                    14.,
                    if filter_editing {
                        theme::accent_soft()
                    } else {
                        theme::faint()
                    },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(theme::FONT_UI))
                        .text_color(search_color)
                        .child(search_text),
                )
                .when(filter_editing, |input| {
                    input.child(div().w(px(1.)).h(px(12.)).bg(rgb(theme::accent_soft())))
                })
                .when(!filter_empty, |input| {
                    input
                        .child(
                            div()
                                .flex_none()
                                .font_features(ui::tnum())
                                .text_size(px(theme::FONT_TINY))
                                .text_color(rgb(theme::faint()))
                                .child(match_count.to_string()),
                        )
                        .child(
                            div()
                                .id("clear-filter")
                                .size(px(18.))
                                .rounded(px(theme::RADIUS_XS))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|style| style.bg(rgba(theme::hover_strong())))
                                .active(|style| style.opacity(0.7))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.pane_mut().filter.clear();
                                    this.refresh_visible();
                                    cx.notify();
                                }))
                                .child(icons::icon(icons::X, 12., theme::muted())),
                        )
                }),
        );
        bar
    }
}
