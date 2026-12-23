//! Bulk rename: one pattern over the selection, previewed before it runs.

use dfe_core::EntryKind;
use dfe_core::rename::{RenameInput, RenameOptions, RenamePlan, build_rename_plan};
use gpui::{
    ClickEvent, Context, FontWeight, ParentElement, Stateful, StatefulInteractiveElement, Styled,
    div, prelude::*, px, rgb, rgba,
};

use crate::app::ExplorerApp;
use crate::icons;
use crate::{theme, ui};

pub(crate) struct BulkRenameState {
    pub(crate) inputs: Vec<RenameInput>,
    pub(crate) pattern: String,
    pub(crate) plan: RenamePlan,
    pub(crate) report: Option<String>,
    pub(crate) running: bool,
}

impl ExplorerApp {
    /// F2 on a multi-selection: rename the whole selection with a pattern.
    pub(crate) fn open_bulk_rename(&mut self, cx: &mut Context<Self>) {
        if self.read_only_here(cx) {
            return;
        }
        let selection = self.pane().selection.clone();
        let visible = self.pane().visible.clone();
        let inputs: Vec<RenameInput> = selection
            .iter()
            .filter_map(|path| visible.iter().find(|entry| &entry.path == path))
            .map(|entry| RenameInput {
                path: entry.path.clone(),
                is_dir: entry.kind == EntryKind::Directory,
                modified_ms: entry.modified_ms,
                created_ms: entry.created_ms,
            })
            .collect();
        if inputs.len() < 2 {
            return;
        }
        let pattern = "{name}".to_string();
        let options = RenameOptions {
            pattern: pattern.clone(),
            ..Default::default()
        };
        let plan = build_rename_plan(&inputs, &options);
        self.bulk_rename = Some(BulkRenameState {
            inputs,
            pattern,
            plan,
            report: None,
            running: false,
        });
        self.sort_menu_open = false;
        self.view_menu_open = false;
        self.pane_mut().path_editing = false;
        self.pane_mut().filter_editing = false;
        cx.notify();
    }

    fn bulk_rename_options(&self) -> RenameOptions {
        RenameOptions {
            pattern: self
                .bulk_rename
                .as_ref()
                .map(|state| state.pattern.clone())
                .unwrap_or_default(),
            ..Default::default()
        }
    }

    fn bulk_rename_replan(&mut self) {
        let options = self.bulk_rename_options();
        if let Some(state) = &mut self.bulk_rename {
            state.plan = build_rename_plan(&state.inputs, &options);
            state.report = None;
        }
    }

    /// Keyboard while the bulk rename panel is open. Returns true when handled.
    pub(crate) fn bulk_rename_key(
        &mut self,
        key: &str,
        typed: Option<&str>,
        mod_key: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.bulk_rename.is_none() {
            return false;
        }
        match key {
            "escape" => {
                self.bulk_rename = None;
            }
            "enter" => self.bulk_rename_apply(cx),
            "backspace" => {
                if let Some(state) = &mut self.bulk_rename {
                    state.pattern.pop();
                }
                self.bulk_rename_replan();
            }
            _ => {
                if !mod_key {
                    if let Some(typed) = typed {
                        if let Some(state) = &mut self.bulk_rename {
                            state.pattern.push_str(typed);
                        }
                        self.bulk_rename_replan();
                    }
                }
            }
        }
        cx.notify();
        true
    }

    pub(crate) fn bulk_rename_apply(&mut self, cx: &mut Context<Self>) {
        let Some(state) = &self.bulk_rename else {
            return;
        };
        if state.running {
            return;
        }
        let pairs = state.plan.final_pairs();
        if pairs.is_empty() {
            self.notice = Some("Nothing to rename - edit the pattern first".to_string());
            cx.notify();
            return;
        }
        if let Some(state) = &mut self.bulk_rename {
            state.running = true;
        }
        self.bulk_rename_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_spawn(async move { dfe_vfs::organize::apply_moves(&pairs) })
                .await;
            this.update(cx, |this, cx| {
                this.bulk_rename_task = None;
                let summary = outcome.summary();
                this.notice = Some(summary.clone());
                this.bulk_rename = None;
                this.redo_moves = None;
                this.reload_tabs();
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(crate) fn bulk_rename_modal(&mut self, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let Some(state) = &self.bulk_rename else {
            return div().id("bulk-rename-empty");
        };
        let count = state.inputs.len();
        let pattern = state.pattern.clone();
        let plan = state.plan.clone();
        let running = state.running;

        let mut preview = Vec::new();
        for (index, step) in plan.steps.iter().take(200).enumerate() {
            let from = short_name(&step.from);
            let to = if step.to.is_empty() {
                "-".to_string()
            } else {
                short_name(&step.to)
            };
            let (icon, color) = match &step.problem {
                Some(_) => (icons::X, theme::rose()),
                None if step.temporary => (icons::ROTATE_CW, theme::amber()),
                None => (icons::ARROW_RIGHT, theme::accent()),
            };
            preview.push(
                div()
                    .id(("bulk-step", index))
                    .py_0p5()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(px(theme::FONT_TINY))
                    .child(icons::icon(icon, 10., color))
                    .child(
                        div()
                            .w(px(150.))
                            .flex_none()
                            .truncate()
                            .text_color(rgb(theme::text_soft()))
                            .child(from),
                    )
                    .child(icons::icon(icons::CHEVRON_RIGHT, 9., theme::faint()))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_color(rgb(match &step.problem {
                                Some(_) => theme::rose(),
                                None => theme::muted(),
                            }))
                            .child(match &step.problem {
                                Some(problem) => format!("{to} - {problem}"),
                                None => to,
                            }),
                    )
                    .into_any_element(),
            );
        }

        div()
            .id("bulk-rename-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme::scrim()))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if !this.bulk_rename.as_ref().is_some_and(|state| state.running) {
                    this.bulk_rename = None;
                }
                cx.notify();
            }))
            .child(
                div()
                    .id("bulk-rename-panel")
                    .w(px((self.window_width - 48.).min(560.)))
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
                            .child(icons::icon(icons::PENCIL, 16., theme::accent()))
                            .child(
                                div()
                                    .font_family(theme::DISPLAY_FONT)
                                    .text_size(px(theme::FONT_HEADLINE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::text()))
                                    .child("Bulk rename"),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::FONT_META))
                                    .text_color(rgb(theme::faint()))
                                    .child(format!("{count} item(s)")),
                            )
                            .child(div().flex_1())
                            .child(
                                div()
                                    .id("bulk-rename-close")
                                    .size(px(26.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgba(theme::hover_strong())))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        if !this
                                            .bulk_rename
                                            .as_ref()
                                            .is_some_and(|state| state.running)
                                        {
                                            this.bulk_rename = None;
                                        }
                                        cx.notify();
                                    }))
                                    .child(icons::icon(icons::X, 13., theme::muted())),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .p_3()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .border_b_1()
                            .border_color(rgba(theme::border_soft()))
                            .child(
                                div()
                                    .text_size(px(theme::FONT_LABEL))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::faint()))
                                    .child("PATTERN"),
                            )
                            .child(
                                div()
                                    .id("bulk-rename-pattern")
                                    .h(px(34.))
                                    .px_3()
                                    .rounded(px(theme::RADIUS_SM))
                                    .border_1()
                                    .border_color(rgba(theme::accent_alpha(0x66)))
                                    .bg(rgb(theme::raised()))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_size(px(theme::FONT_UI))
                                    .child(div().truncate().child(pattern))
                                    .child(
                                        div().w(px(1.)).h(px(15.)).bg(rgb(theme::accent_soft())),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::FONT_TINY))
                                    .text_color(rgb(theme::faint()))
                                    .child("{name} {ext} {n} {date} {created} {parent}"),
                            ),
                    )
                    .child(
                        div()
                            .id("bulk-rename-preview")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .scrollbar_width(px(8.))
                            .p_3()
                            .flex()
                            .flex_col()
                            .children(preview),
                    )
                    .child(
                        div()
                            .h(px(44.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_4()
                            .border_t_1()
                            .border_color(rgba(theme::border_soft()))
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::faint()))
                            .child(plan.summary())
                            .child(div().flex_1())
                            .child(ui::kbd("enter"))
                            .child("apply")
                            .child(ui::kbd("esc"))
                            .child("close")
                            .child(
                                div()
                                    .id("bulk-rename-apply")
                                    .h(px(28.))
                                    .px_3()
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(if plan.has_ready() && !running {
                                        rgb(theme::accent())
                                    } else {
                                        rgb(theme::raised_hover())
                                    })
                                    .flex()
                                    .items_center()
                                    .text_size(px(theme::FONT_UI))
                                    .text_color(if plan.has_ready() && !running {
                                        rgb(theme::on_accent())
                                    } else {
                                        rgb(theme::faint())
                                    })
                                    .when(plan.has_ready() && !running, |button| {
                                        button.cursor_pointer().on_click(cx.listener(
                                            |this, _: &ClickEvent, _, cx| {
                                                this.bulk_rename_apply(cx);
                                            },
                                        ))
                                    })
                                    .child(if running { "Renaming…" } else { "Apply" }),
                            ),
                    ),
            )
    }
}

fn short_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string())
}
