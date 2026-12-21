//! The paste conflict prompt: replace, skip or keep both, per item.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui::{
    ClickEvent, Context, Div, FontWeight, ParentElement, Stateful, StatefulInteractiveElement,
    Styled, div, prelude::*, px, rgb, rgba,
};

use crate::app::{ConflictChoice, ExplorerApp};
use crate::icons;
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn set_conflict_choice(
        &mut self,
        index: usize,
        choice: ConflictChoice,
        cx: &mut Context<Self>,
    ) {
        if let Some(prompt) = self.conflict.as_mut() {
            if let Some(item) = prompt.items.get_mut(index) {
                item.choice = choice;
            }
        }
        cx.notify();
    }

    /// Give every conflicting item the first one's choice.
    pub(crate) fn apply_conflict_choice_to_all(&mut self, cx: &mut Context<Self>) {
        if let Some(prompt) = self.conflict.as_mut() {
            if let Some(first) = prompt.items.first().map(|item| item.choice) {
                for item in &mut prompt.items {
                    item.choice = first;
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn cancel_conflict(&mut self, cx: &mut Context<Self>) {
        self.conflict = None;
        cx.notify();
    }

    pub(crate) fn resolve_conflict(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.conflict.take() else {
            return;
        };
        let decisions: HashMap<String, ConflictChoice> = prompt
            .items
            .iter()
            .map(|item| (item.source.clone(), item.choice))
            .collect();
        self.start_file_transfer(
            PathBuf::from(&prompt.destination),
            prompt.mode,
            prompt.sources,
            decisions,
            cx,
        );
    }

    pub(crate) fn conflict_modal(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(prompt) = self.conflict.as_ref() else {
            return div().id("conflict-empty");
        };
        let destination = prompt.destination.clone();
        let items: Vec<(String, ConflictChoice)> = prompt
            .items
            .iter()
            .map(|item| (item.name.clone(), item.choice))
            .collect();
        let count = items.len();
        let mut list = div()
            .id("conflict-list")
            .max_h(px(250.))
            .overflow_y_scroll()
            .scrollbar_width(px(8.))
            .flex()
            .flex_col()
            .gap_1();
        for (index, (name, choice)) in items.into_iter().enumerate() {
            let mut row = div()
                .flex()
                .items_center()
                .gap_2()
                .py_1()
                .border_b_1()
                .border_color(rgba(theme::BORDER_SOFT))
                .child(icons::icon(icons::FILE, 14., theme::MUTED))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::TEXT_SOFT))
                        .child(name),
                );
            for (label, option, icon) in [
                ("Replace", ConflictChoice::Replace, icons::ROTATE_CW),
                ("Skip", ConflictChoice::Skip, icons::X),
                ("Keep both", ConflictChoice::KeepBoth, icons::COPY),
            ] {
                let active = choice == option;
                row = row.child(
                    ui::pill_button(
                        format!("conflict-{index}-{}", label.replace(' ', "-")),
                        label,
                        icon,
                    )
                    .when(active, |pill| {
                        pill.bg(rgba(theme::ACCENT_WASH))
                            .border_color(rgba(theme::accent_alpha(0x55)))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_conflict_choice(index, option, cx);
                    })),
                );
            }
            list = list.child(row);
        }
        div()
            .id("conflict-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme::SCRIM))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel_conflict(cx)))
            .child(
                div()
                    .id("conflict-panel")
                    .w(px(560.))
                    .rounded(px(theme::RADIUS_XL))
                    .border_1()
                    .border_color(rgba(theme::BORDER_STRONG))
                    .bg(rgb(theme::POPOVER))
                    .shadow_lg()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .size(px(32.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(rgb(theme::FOLDER_AMBER))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icons::icon(
                                        icons::COPY,
                                        16.,
                                        theme::ON_FOLDER_AMBER,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::FONT_HEADLINE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT))
                                    .child(format!("{count} item(s) already exist")),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(theme::FONT_META))
                            .text_color(rgb(theme::MUTED))
                            .child(destination),
                    )
                    .child(list)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .pt_2()
                            .child(
                                ui::pill_button("conflict-all", "Apply to all", icons::CHECK)
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _, cx| {
                                            this.apply_conflict_choice_to_all(cx);
                                        },
                                    )),
                            )
                            .child(div().flex_1())
                            .child(
                                ui::pill_button("conflict-cancel", "Cancel", icons::X)
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _, cx| {
                                            this.cancel_conflict(cx);
                                        },
                                    )),
                            )
                            .child(
                                ui::pill_button("conflict-continue", "Continue", icons::CHECK)
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _, cx| {
                                            this.resolve_conflict(cx);
                                        },
                                    )),
                            ),
                    ),
            )
    }
}
