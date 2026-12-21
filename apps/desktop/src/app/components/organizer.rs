//! Rules-based organizer: edit rules, preview every step, apply, undo.
//!
//! The plan itself is pure (`dfe_core::organize`); this file only edits rules,
//! shows the dry run and hands the ready steps to `dfe_vfs::organize`.

use std::path::Path;

use dfe_core::organize::{
    FileKind, OrganizePlan, OrganizerRule, PlanAction, RuleAction, build_plan, next_rule_id,
};
use dfe_vfs::organize::{apply_plan, collect_inputs, last_journal, now_ms, undo_last};
use gpui::{
    ClickEvent, Context, FontWeight, ParentElement, Stateful, StatefulInteractiveElement, Styled,
    div, prelude::*, px, rgb, rgba,
};

use crate::app::ExplorerApp;
use crate::icons;
use crate::{theme, ui};

/// Which single-line field has the keyboard.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OrganizerFieldKind {
    RuleName,
    NameContains,
    Extensions,
    MinSize,
    MaxSize,
    Older,
    Newer,
    Destination,
}

impl OrganizerFieldKind {
    const ALL: [OrganizerFieldKind; 7] = [
        OrganizerFieldKind::RuleName,
        OrganizerFieldKind::NameContains,
        OrganizerFieldKind::Extensions,
        OrganizerFieldKind::MinSize,
        OrganizerFieldKind::MaxSize,
        OrganizerFieldKind::Older,
        OrganizerFieldKind::Newer,
    ];
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct OrganizerFocus {
    pub(crate) rule: usize,
    pub(crate) field: OrganizerFieldKind,
}

/// A rule plus the raw text of its numeric fields, so a half-typed number
/// never gets lost.
#[derive(Clone)]
pub(crate) struct RuleDraft {
    pub(crate) rule: OrganizerRule,
    pub(crate) min_size: String,
    pub(crate) max_size: String,
    pub(crate) older: String,
    pub(crate) newer: String,
}

impl RuleDraft {
    pub(crate) fn from_rule(rule: OrganizerRule) -> Self {
        Self {
            min_size: rule
                .conditions
                .min_size_mb
                .map(|value| value.to_string())
                .unwrap_or_default(),
            max_size: rule
                .conditions
                .max_size_mb
                .map(|value| value.to_string())
                .unwrap_or_default(),
            older: rule
                .conditions
                .older_days
                .map(|value| value.to_string())
                .unwrap_or_default(),
            newer: rule
                .conditions
                .newer_days
                .map(|value| value.to_string())
                .unwrap_or_default(),
            rule,
        }
    }

    pub(crate) fn to_rule(&self) -> OrganizerRule {
        let mut rule = self.rule.clone();
        rule.conditions.min_size_mb = parse_number(&self.min_size);
        rule.conditions.max_size_mb = parse_number(&self.max_size);
        rule.conditions.older_days = parse_number(&self.older);
        rule.conditions.newer_days = parse_number(&self.newer);
        rule
    }

    fn text_mut(&mut self, field: OrganizerFieldKind) -> Option<&mut String> {
        match field {
            OrganizerFieldKind::RuleName => Some(&mut self.rule.name),
            OrganizerFieldKind::NameContains => Some(&mut self.rule.conditions.name_contains),
            OrganizerFieldKind::Extensions => Some(&mut self.rule.conditions.extensions),
            OrganizerFieldKind::MinSize => Some(&mut self.min_size),
            OrganizerFieldKind::MaxSize => Some(&mut self.max_size),
            OrganizerFieldKind::Older => Some(&mut self.older),
            OrganizerFieldKind::Newer => Some(&mut self.newer),
            OrganizerFieldKind::Destination => match &mut self.rule.action {
                RuleAction::MoveTo(text)
                | RuleAction::MoveToTemplate(text)
                | RuleAction::RenameTemplate(text) => Some(text),
                RuleAction::Recycle => None,
            },
        }
    }
}

fn parse_number(text: &str) -> Option<u64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        trimmed.parse().ok()
    }
}

pub(crate) struct OrganizerState {
    pub(crate) root: String,
    pub(crate) drafts: Vec<RuleDraft>,
    pub(crate) focus: Option<OrganizerFocus>,
    pub(crate) plan: Option<OrganizePlan>,
    pub(crate) report: Option<String>,
    pub(crate) running: bool,
    pub(crate) can_undo: bool,
}

impl ExplorerApp {
    pub(crate) fn open_organizer(&mut self, cx: &mut Context<Self>) {
        let path = self.current_path();
        if dfe_vfs::is_archive_path(&path)
            || dfe_vfs::is_remote_path(&path)
            || dfe_vfs::is_recycle_path(&path)
        {
            self.notice = Some("The organizer works on local folders".to_string());
            cx.notify();
            return;
        }
        let root = if Path::new(&path).is_dir() {
            path
        } else {
            Path::new(&path)
                .parent()
                .map(|parent| parent.to_string_lossy().to_string())
                .unwrap_or(path)
        };
        let mut rules = self.settings.organizer_rules.clone();
        if rules.is_empty() {
            rules.push(default_rule());
        }
        self.organizer = Some(OrganizerState {
            root,
            drafts: rules.into_iter().map(RuleDraft::from_rule).collect(),
            focus: Some(OrganizerFocus {
                rule: 0,
                field: OrganizerFieldKind::RuleName,
            }),
            plan: None,
            report: None,
            running: false,
            can_undo: last_journal().is_some(),
        });
        self.organizer_preview(cx);
    }

    fn close_organizer(&mut self, cx: &mut Context<Self>) {
        self.save_organizer_rules();
        self.organizer = None;
        cx.notify();
    }

    pub(crate) fn save_organizer_rules(&mut self) {
        let Some(state) = &self.organizer else {
            return;
        };
        self.settings.organizer_rules = state.drafts.iter().map(RuleDraft::to_rule).collect();
        dfe_vfs::settings::save(&self.settings);
    }

    fn organizer_add_rule(&mut self) {
        if let Some(state) = &mut self.organizer {
            let existing: Vec<OrganizerRule> =
                state.drafts.iter().map(RuleDraft::to_rule).collect();
            let rule = OrganizerRule {
                id: next_rule_id(&existing),
                action: RuleAction::MoveToTemplate("{kind}".to_string()),
                ..Default::default()
            };
            state.drafts.push(RuleDraft::from_rule(rule));
            state.plan = None;
            state.report = None;
        }
    }

    fn organizer_remove_rule(&mut self, index: usize) {
        if let Some(state) = &mut self.organizer {
            if index < state.drafts.len() {
                state.drafts.remove(index);
            }
            state.plan = None;
            state.report = None;
            state.focus = None;
        }
    }

    fn organizer_set_action(&mut self, index: usize, action: &str) {
        if let Some(state) = &mut self.organizer {
            if let Some(draft) = state.drafts.get_mut(index) {
                let template = draft.rule.action.template().to_string();
                draft.rule.action = match action {
                    "moveTo" => RuleAction::MoveTo(if template.is_empty() {
                        "Sorted".to_string()
                    } else {
                        template
                    }),
                    "moveToTemplate" => RuleAction::MoveToTemplate(if template.is_empty() {
                        "{kind}".to_string()
                    } else {
                        template
                    }),
                    "renameTemplate" => RuleAction::RenameTemplate(if template.is_empty() {
                        "{name}-{ext}".to_string()
                    } else {
                        template
                    }),
                    _ => RuleAction::Recycle,
                };
                state.plan = None;
            }
        }
    }

    pub(crate) fn organizer_preview(&mut self, cx: &mut Context<Self>) {
        let Some(state) = &mut self.organizer else {
            return;
        };
        let rules: Vec<OrganizerRule> = state.drafts.iter().map(RuleDraft::to_rule).collect();
        match collect_inputs(&state.root) {
            Ok(inputs) => {
                let plan = build_plan(&state.root, &inputs, &rules, now_ms());
                state.report = Some(plan.summary.headline());
                state.plan = Some(plan);
            }
            Err(error) => {
                state.report = Some(error);
                state.plan = None;
            }
        }
        cx.notify();
    }

    pub(crate) fn organizer_apply(&mut self, cx: &mut Context<Self>) {
        let Some(plan) = self.organizer.as_ref().and_then(|state| state.plan.clone()) else {
            self.notice = Some("Preview the plan first".to_string());
            cx.notify();
            return;
        };
        if !plan.has_ready_steps() {
            self.notice = Some("Nothing to apply - the plan has no ready steps".to_string());
            cx.notify();
            return;
        }
        if self.organizer.as_ref().is_some_and(|state| state.running) {
            return;
        }
        if let Some(state) = &mut self.organizer {
            state.running = true;
        }
        self.save_organizer_rules();
        self.organizer_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx.background_spawn(async move { apply_plan(&plan) }).await;
            this.update(cx, |this, cx| {
                this.organizer_task = None;
                let summary = outcome.summary();
                let failures = outcome.failed.clone();
                if let Some(state) = &mut this.organizer {
                    state.running = false;
                    state.plan = None;
                    state.can_undo = outcome.journal.is_some();
                    state.report = Some(if failures.is_empty() {
                        summary.clone()
                    } else {
                        format!(
                            "{summary} - first failure: {}: {}",
                            failures[0].0, failures[0].1
                        )
                    });
                }
                this.notice = Some(summary);
                this.reload_tabs();
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(crate) fn organizer_undo(&mut self, cx: &mut Context<Self>) {
        if self.organizer.as_ref().is_some_and(|state| state.running) {
            return;
        }
        if let Some(state) = &mut self.organizer {
            state.running = true;
        }
        self.organizer_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx.background_spawn(async { undo_last() }).await;
            this.update(cx, |this, cx| {
                this.organizer_task = None;
                let summary = match outcome {
                    Some(outcome) => outcome.summary(),
                    None => "Nothing to undo".to_string(),
                };
                if let Some(state) = &mut this.organizer {
                    state.running = false;
                    state.can_undo = last_journal().is_some();
                    state.plan = None;
                    state.report = Some(summary.clone());
                }
                this.notice = Some(summary);
                this.reload_tabs();
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Keyboard routing while the organizer is open. Returns true when the
    /// key was handled.
    pub(crate) fn organizer_key(
        &mut self,
        key: &str,
        typed: Option<&str>,
        mod_key: bool,
        shift: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.organizer.is_none() {
            return false;
        }
        match key {
            "escape" => {
                self.close_organizer(cx);
                return true;
            }
            "enter" => {
                self.organizer_preview(cx);
                return true;
            }
            "tab" => {
                self.organizer_cycle_focus(shift);
                cx.notify();
                return true;
            }
            "backspace" => {
                if let Some(state) = &mut self.organizer {
                    if let Some(focus) = state.focus {
                        if let Some(draft) = state.drafts.get_mut(focus.rule) {
                            if let Some(text) = draft.text_mut(focus.field) {
                                text.pop();
                            }
                        }
                    }
                    state.plan = None;
                }
                cx.notify();
                return true;
            }
            _ => {}
        }
        if !mod_key {
            if let Some(typed) = typed {
                if let Some(state) = &mut self.organizer {
                    if let Some(focus) = state.focus {
                        if let Some(draft) = state.drafts.get_mut(focus.rule) {
                            if let Some(text) = draft.text_mut(focus.field) {
                                text.push_str(typed);
                            }
                        }
                    }
                    state.plan = None;
                }
                cx.notify();
            }
        }
        // The organizer is modal: nothing behind it sees the keyboard.
        true
    }

    fn organizer_focus_order(&self) -> Vec<OrganizerFocus> {
        let mut order = Vec::new();
        if let Some(state) = &self.organizer {
            for (index, draft) in state.drafts.iter().enumerate() {
                for field in OrganizerFieldKind::ALL {
                    order.push(OrganizerFocus { rule: index, field });
                }
                if matches!(
                    draft.rule.action,
                    RuleAction::MoveTo(_)
                        | RuleAction::MoveToTemplate(_)
                        | RuleAction::RenameTemplate(_)
                ) {
                    order.push(OrganizerFocus {
                        rule: index,
                        field: OrganizerFieldKind::Destination,
                    });
                }
            }
        }
        order
    }

    fn organizer_cycle_focus(&mut self, backwards: bool) {
        let order = self.organizer_focus_order();
        if order.is_empty() {
            return;
        }
        let current = self.organizer.as_ref().and_then(|state| state.focus);
        let position = current.and_then(|focus| order.iter().position(|item| *item == focus));
        let next = match (position, backwards) {
            (Some(index), false) => (index + 1) % order.len(),
            (Some(index), true) => (index + order.len() - 1) % order.len(),
            (None, false) => 0,
            (None, true) => order.len() - 1,
        };
        if let Some(state) = &mut self.organizer {
            state.focus = Some(order[next]);
        }
    }

    /// One editable text field. The focused field shows a caret.
    fn organizer_field(
        &mut self,
        index: usize,
        field: OrganizerFieldKind,
        text: String,
        placeholder: &str,
        focused: bool,
        width: Option<f32>,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let mut element = div()
            .id(("org-field", index * 16 + field as usize))
            .h(px(26.))
            .px_2()
            .rounded(px(theme::RADIUS_XS))
            .border_1()
            .border_color(rgba(if focused {
                theme::accent_alpha(0x66)
            } else {
                theme::border()
            }))
            .bg(rgb(theme::raised()))
            .flex()
            .items_center()
            .gap_1()
            .cursor_text()
            .text_size(px(theme::FONT_META))
            .when_some(width, |element, width| element.w(px(width)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if let Some(state) = &mut this.organizer {
                    state.focus = Some(OrganizerFocus { rule: index, field });
                }
                cx.notify();
            }));
        element = if text.is_empty() {
            element.child(
                div()
                    .text_color(rgb(theme::faint()))
                    .child(placeholder.to_string()),
            )
        } else {
            element.child(div().min_w_0().truncate().child(text))
        };
        if focused {
            element = element.child(
                div()
                    .w(px(1.))
                    .h(px(13.))
                    .flex_none()
                    .bg(rgb(theme::accent())),
            );
        }
        element
    }

    /// A small toggle chip.
    fn organizer_chip(
        &mut self,
        id: (&'static str, usize),
        label: impl Into<String>,
        active: bool,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self) + 'static,
    ) -> Stateful<gpui::Div> {
        div()
            .id(id)
            .h(px(24.))
            .px_2()
            .rounded(px(theme::RADIUS_XS))
            .border_1()
            .border_color(rgba(if active {
                theme::accent_alpha(0x66)
            } else {
                theme::border_soft()
            }))
            .bg(if active {
                rgba(theme::accent_wash())
            } else {
                rgb(theme::raised())
            })
            .flex()
            .items_center()
            .cursor_pointer()
            .text_size(px(theme::FONT_TINY))
            .text_color(rgb(if active {
                theme::accent_soft()
            } else {
                theme::muted()
            }))
            .hover(|style| style.bg(rgba(theme::hover())))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                on_click(this);
                cx.notify();
            }))
            .child(label.into())
    }

    pub(crate) fn organizer_modal(&mut self, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let Some(state) = &self.organizer else {
            return div().id("organizer-empty");
        };
        let root = state.root.clone();
        let drafts = state.drafts.clone();
        let focus = state.focus;
        let plan = state.plan.clone();
        let report = state.report.clone();
        let running = state.running;
        let can_undo = state.can_undo;
        let ready = plan.as_ref().is_some_and(OrganizePlan::has_ready_steps);

        let mut rule_cards = Vec::new();
        for (index, draft) in drafts.iter().enumerate() {
            let is_focused =
                |field: OrganizerFieldKind| focus == Some(OrganizerFocus { rule: index, field });
            let action = draft.rule.action.clone();
            let mut card = div()
                .id(("org-rule", index))
                .flex_none()
                .p_2()
                .rounded(px(theme::RADIUS_MD))
                .border_1()
                .border_color(rgba(theme::border_soft()))
                .bg(rgb(theme::raised()))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(theme::FONT_TINY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::faint()))
                                .child(format!("RULE {}", index + 1)),
                        )
                        .child(self.organizer_field(
                            index,
                            OrganizerFieldKind::RuleName,
                            draft.rule.name.clone(),
                            "Name",
                            is_focused(OrganizerFieldKind::RuleName),
                            Some(130.),
                            cx,
                        ))
                        .child(div().flex_1())
                        .child(self.organizer_chip(
                            ("org-enabled", index),
                            if draft.rule.enabled { "On" } else { "Off" },
                            draft.rule.enabled,
                            cx,
                            move |this| {
                                if let Some(state) = &mut this.organizer {
                                    if let Some(draft) = state.drafts.get_mut(index) {
                                        draft.rule.enabled = !draft.rule.enabled;
                                        state.plan = None;
                                    }
                                }
                            },
                        ))
                        .child(
                            ui::icon_button(("org-remove", index), icons::X, false).on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.organizer_remove_rule(index);
                                    cx.notify();
                                }),
                            ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(label_text("Name has"))
                        .child(self.organizer_field(
                            index,
                            OrganizerFieldKind::NameContains,
                            draft.rule.conditions.name_contains.clone(),
                            "any",
                            is_focused(OrganizerFieldKind::NameContains),
                            None,
                            cx,
                        ))
                        .child(label_text("Ext"))
                        .child(self.organizer_field(
                            index,
                            OrganizerFieldKind::Extensions,
                            draft.rule.conditions.extensions.clone(),
                            "any",
                            is_focused(OrganizerFieldKind::Extensions),
                            Some(90.),
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .child(label_text("Kind"))
                        .child(self.organizer_chip(
                            ("org-kind-any", index),
                            "Any",
                            draft.rule.conditions.kind.is_none(),
                            cx,
                            move |this| {
                                if let Some(state) = &mut this.organizer {
                                    if let Some(draft) = state.drafts.get_mut(index) {
                                        draft.rule.conditions.kind = None;
                                        state.plan = None;
                                    }
                                }
                            },
                        ))
                        .children(FileKind::ALL.map(|kind| {
                            self.organizer_chip(
                                ("org-kind", index * 8 + kind as usize),
                                kind.label(),
                                draft.rule.conditions.kind == Some(kind),
                                cx,
                                move |this| {
                                    if let Some(state) = &mut this.organizer {
                                        if let Some(draft) = state.drafts.get_mut(index) {
                                            draft.rule.conditions.kind = Some(kind);
                                            state.plan = None;
                                        }
                                    }
                                },
                            )
                        })),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .child(label_text("Size MB"))
                        .child(self.organizer_field(
                            index,
                            OrganizerFieldKind::MinSize,
                            draft.min_size.clone(),
                            "min",
                            is_focused(OrganizerFieldKind::MinSize),
                            Some(54.),
                            cx,
                        ))
                        .child(label_text("to"))
                        .child(self.organizer_field(
                            index,
                            OrganizerFieldKind::MaxSize,
                            draft.max_size.clone(),
                            "max",
                            is_focused(OrganizerFieldKind::MaxSize),
                            Some(54.),
                            cx,
                        ))
                        .child(label_text("Older days"))
                        .child(self.organizer_field(
                            index,
                            OrganizerFieldKind::Older,
                            draft.older.clone(),
                            "any",
                            is_focused(OrganizerFieldKind::Older),
                            Some(54.),
                            cx,
                        ))
                        .child(label_text("Newer days"))
                        .child(self.organizer_field(
                            index,
                            OrganizerFieldKind::Newer,
                            draft.newer.clone(),
                            "any",
                            is_focused(OrganizerFieldKind::Newer),
                            Some(54.),
                            cx,
                        )),
                );

            let mut action_row = div()
                .flex()
                .items_center()
                .gap_1()
                .child(label_text("Then"))
                .child(self.organizer_chip(
                    ("org-action-move", index),
                    "Move to folder",
                    matches!(action, RuleAction::MoveTo(_)),
                    cx,
                    move |this| this.organizer_set_action(index, "moveTo"),
                ))
                .child(self.organizer_chip(
                    ("org-action-template", index),
                    "Move by template",
                    matches!(action, RuleAction::MoveToTemplate(_)),
                    cx,
                    move |this| this.organizer_set_action(index, "moveToTemplate"),
                ))
                .child(self.organizer_chip(
                    ("org-action-rename", index),
                    "Rename",
                    matches!(action, RuleAction::RenameTemplate(_)),
                    cx,
                    move |this| this.organizer_set_action(index, "renameTemplate"),
                ))
                .child(self.organizer_chip(
                    ("org-action-recycle", index),
                    "Recycle Bin",
                    matches!(action, RuleAction::Recycle),
                    cx,
                    move |this| this.organizer_set_action(index, "recycle"),
                ));
            if !matches!(action, RuleAction::Recycle) {
                action_row = action_row.child(self.organizer_field(
                    index,
                    OrganizerFieldKind::Destination,
                    action.template().to_string(),
                    match action {
                        RuleAction::MoveTo(_) => "Folder, absolute or inside this folder",
                        RuleAction::RenameTemplate(_) => "{name}-{ext}",
                        _ => "{kind}\\{year}",
                    },
                    is_focused(OrganizerFieldKind::Destination),
                    None,
                    cx,
                ));
            }
            card = card.child(action_row).child(
                div()
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::faint()))
                    .child("Template: {name} {ext} {kind} {year} {month} {day}"),
            );
            rule_cards.push(card.into_any_element());
        }

        let mut preview_rows = Vec::new();
        if let Some(plan) = &plan {
            for (index, step) in plan.steps.iter().take(200).enumerate() {
                let name = Path::new(&step.source)
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| step.source.clone());
                let target = step
                    .target
                    .as_deref()
                    .map(|target| {
                        Path::new(target)
                            .strip_prefix(&root)
                            .map(|rest| rest.to_string_lossy().to_string())
                            .unwrap_or_else(|_| target.to_string())
                    })
                    .unwrap_or_else(|| "Recycle Bin".to_string());
                let (icon, color) = match (&step.problem, step.action) {
                    (Some(_), _) => (icons::X, theme::rose()),
                    (None, PlanAction::Recycle) => (icons::TRASH_2, theme::amber()),
                    (None, PlanAction::Rename) => (icons::PENCIL, theme::accent()),
                    (None, PlanAction::Move) => (icons::ARROW_RIGHT, theme::accent()),
                };
                preview_rows.push(
                    div()
                        .id(("org-step", index))
                        .py_0p5()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_size(px(theme::FONT_TINY))
                        .child(icons::icon(icon, 11., color))
                        .child(
                            div()
                                .w(px(120.))
                                .flex_none()
                                .truncate()
                                .text_color(rgb(theme::text_soft()))
                                .child(name),
                        )
                        .child(icons::icon(icons::CHEVRON_RIGHT, 10., theme::faint()))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_color(rgb(if step.problem.is_some() {
                                    theme::rose()
                                } else {
                                    theme::muted()
                                }))
                                .child(match &step.problem {
                                    Some(problem) => format!("{target} - {problem}"),
                                    None => target,
                                }),
                        )
                        .into_any_element(),
                );
            }
            for (index, path) in plan.unmatched.iter().take(100).enumerate() {
                let name = Path::new(path)
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.clone());
                preview_rows.push(
                    div()
                        .id(("org-unmatched", index))
                        .py_0p5()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::faint()))
                        .child(icons::icon(icons::INFO, 11., theme::faint()))
                        .child(div().min_w_0().truncate().child(name))
                        .child("no rule matched")
                        .into_any_element(),
                );
            }
            for (index, warning) in plan.warnings.iter().enumerate() {
                preview_rows.push(
                    div()
                        .id(("org-warning", index))
                        .py_0p5()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::amber()))
                        .child(warning.clone())
                        .into_any_element(),
                );
            }
        }

        div()
            .id("organizer-scrim")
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
                this.close_organizer(cx);
            }))
            .child(
                div()
                    .id("organizer-panel")
                    .w(px((self.window_width - 48.).min(960.)))
                    .h(px((self.window_height - 72.).min(680.)))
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
                                    .child("Organizer"),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(theme::FONT_META))
                                    .text_color(rgb(theme::faint()))
                                    .child(root.clone()),
                            )
                            .child(div().flex_1())
                            .child(
                                div()
                                    .id("organizer-close")
                                    .size(px(26.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgba(theme::hover_strong())))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.close_organizer(cx);
                                    }))
                                    .child(icons::icon(icons::X, 13., theme::muted())),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .child(
                                div()
                                    .w(px(0.))
                                    .flex_1()
                                    .min_w_0()
                                    .min_h_0()
                                    .flex()
                                    .flex_col()
                                    .border_r_1()
                                    .border_color(rgba(theme::border_soft()))
                                    .child(
                                        div()
                                            .id("org-rules")
                                            .flex_1()
                                            .min_h_0()
                                            .overflow_y_scroll()
                                            .scrollbar_width(px(8.))
                                            .p_2()
                                            .flex()
                                            .flex_col()
                                            .gap_2()
                                            .children(rule_cards),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .p_2()
                                            .border_t_1()
                                            .border_color(rgba(theme::border_soft()))
                                            .child(
                                                div()
                                                    .id("org-add-rule")
                                                    .h(px(28.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .border_1()
                                                    .border_dashed()
                                                    .border_color(rgba(theme::border()))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .gap_1()
                                                    .cursor_pointer()
                                                    .text_size(px(theme::FONT_UI))
                                                    .text_color(rgb(theme::accent_soft()))
                                                    .hover(|style| style.bg(rgba(theme::hover())))
                                                    .on_click(cx.listener(
                                                        |this, _: &ClickEvent, _, cx| {
                                                            this.organizer_add_rule();
                                                            cx.notify();
                                                        },
                                                    ))
                                                    .child(icons::icon(
                                                        icons::PLUS,
                                                        12.,
                                                        theme::accent(),
                                                    ))
                                                    .child("Add rule"),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(0.))
                                    .flex_1()
                                    .min_w_0()
                                    .min_h_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .flex_none()
                                            .p_2()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .border_b_1()
                                            .border_color(rgba(theme::border_soft()))
                                            .child(
                                                div()
                                                    .id("org-preview")
                                                    .h(px(28.))
                                                    .px_3()
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(rgb(theme::accent()))
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .cursor_pointer()
                                                    .text_size(px(theme::FONT_UI))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(theme::on_accent()))
                                                    .on_click(cx.listener(
                                                        |this, _: &ClickEvent, _, cx| {
                                                            this.organizer_preview(cx);
                                                        },
                                                    ))
                                                    .child(icons::icon(
                                                        icons::EYE,
                                                        12.,
                                                        theme::on_accent(),
                                                    ))
                                                    .child("Preview"),
                                            )
                                            .child(
                                                div()
                                                    .id("org-apply")
                                                    .h(px(28.))
                                                    .px_3()
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(if ready && !running {
                                                        rgb(theme::accent_soft())
                                                    } else {
                                                        rgb(theme::raised_hover())
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .text_size(px(theme::FONT_UI))
                                                    .text_color(if ready && !running {
                                                        rgb(theme::on_accent())
                                                    } else {
                                                        rgb(theme::faint())
                                                    })
                                                    .when(ready && !running, |button| {
                                                        button.cursor_pointer().on_click(
                                                            cx.listener(
                                                                |this, _: &ClickEvent, _, cx| {
                                                                    this.organizer_apply(cx);
                                                                },
                                                            ),
                                                        )
                                                    })
                                                    .child("Apply"),
                                            )
                                            .child(div().flex_1())
                                            .child(
                                                div()
                                                    .id("org-undo")
                                                    .h(px(28.))
                                                    .px_2()
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .border_1()
                                                    .border_color(rgba(theme::border()))
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .text_size(px(theme::FONT_UI))
                                                    .text_color(rgb(if can_undo && !running {
                                                        theme::text_soft()
                                                    } else {
                                                        theme::faint()
                                                    }))
                                                    .when(can_undo && !running, |button| {
                                                        button
                                                            .cursor_pointer()
                                                            .hover(|style| {
                                                                style.bg(rgba(theme::hover()))
                                                            })
                                                            .on_click(cx.listener(
                                                                |this, _: &ClickEvent, _, cx| {
                                                                    this.organizer_undo(cx);
                                                                },
                                                            ))
                                                    })
                                                    .child(icons::icon(
                                                        icons::ROTATE_CW,
                                                        12.,
                                                        theme::muted(),
                                                    ))
                                                    .child("Undo"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .px_2()
                                            .py_1()
                                            .min_h(px(20.))
                                            .text_size(px(theme::FONT_TINY))
                                            .text_color(rgb(theme::muted()))
                                            .child(report.unwrap_or_else(|| {
                                                if running {
                                                    "Working…".to_string()
                                                } else {
                                                    "Preview shows every step before anything moves"
                                                        .to_string()
                                                }
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id("org-steps")
                                            .flex_1()
                                            .min_h_0()
                                            .overflow_y_scroll()
                                            .scrollbar_width(px(8.))
                                            .px_2()
                                            .pb_2()
                                            .flex()
                                            .flex_col()
                                            .children(preview_rows),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .h(px(32.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_4()
                            .border_t_1()
                            .border_color(rgba(theme::border_soft()))
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::faint()))
                            .child("Only the latest applied batch can be undone")
                            .child(div().flex_1())
                            .child(ui::kbd("tab"))
                            .child("next field")
                            .child(ui::kbd("enter"))
                            .child("preview")
                            .child(ui::kbd("esc"))
                            .child("close"),
                    ),
            )
    }
}

fn label_text(label: &'static str) -> gpui::Div {
    div()
        .text_size(px(theme::FONT_TINY))
        .text_color(rgb(theme::faint()))
        .child(label)
}

fn default_rule() -> OrganizerRule {
    OrganizerRule {
        id: 1,
        action: RuleAction::MoveToTemplate("{kind}".to_string()),
        ..Default::default()
    }
}
