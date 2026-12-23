//! The Deep Uninstaller page: inventory, leftover scanning and cleanup.

use std::time::Duration;

use dfe_core::{InstallScope, InstalledApp, Leftover, LeftoverKind, LeftoverTier, ScanMode};
use dfe_vfs::scan_leftovers;
use gpui::{
    Animation, AnimationExt, AnyElement, ClickEvent, Context, Div, FontWeight, ParentElement,
    Stateful, StatefulInteractiveElement, Styled, div, img, millis, prelude::*, px, relative, rgb,
    rgba,
};

use crate::app::{AppChip, AppPage, AppsTab, ExplorerApp, UninstallStep, UninstallWizard};
use crate::icons;
use crate::state::format_bytes;
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn open_uninstaller(&mut self, cx: &mut Context<Self>) {
        self.set_page(AppPage::Uninstaller, cx);
        self.ensure_apps(cx);
        self.running_paths = dfe_vfs::running_process_paths();
        self.quarantine_batches = dfe_vfs::quarantine::list_batches();
        if cfg!(windows) && !dfe_vfs::is_elevated() && !self.elevate_asked {
            self.elevate_asked = true;
            self.elevate_prompt = true;
            cx.notify();
        }
    }

    pub(crate) fn leftover_modal(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("leftover-modal")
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
                this.close_leftover(cx);
            }))
            .child(
                div()
                    .id("leftover-modal-panel")
                    .w(px(760.))
                    .max_h(relative(0.86))
                    .overflow_y_scroll()
                    .scrollbar_width(px(8.))
                    .rounded(px(theme::RADIUS_XL))
                    .shadow_lg()
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                    .child(self.active_app_details(cx)),
            )
    }

    fn close_leftover(&mut self, cx: &mut Context<Self>) {
        self.app_active = None;
        self.inspect_target = None;
        self.leftover = None;
        self.leftover_scanning = false;
        self.leftover_deleting = false;
        self.leftover_failed.clear();
        self.leftover_holders.clear();
        self.leftover_holder_by_path.clear();
        self.confirm_registry = false;
        cx.notify();
    }

    pub(crate) fn inspect_app(&mut self, id: String, cx: &mut Context<Self>) {
        self.leftover_failed.clear();
        self.leftover_holders.clear();
        self.leftover_holder_by_path.clear();
        let Some(app) = self.apps.iter().find(|app| app.id == id).cloned() else {
            return;
        };
        self.inspect_entry(app, cx);
    }

    pub(crate) fn inspect_entry(&mut self, app: InstalledApp, cx: &mut Context<Self>) {
        self.app_active = Some(app.id.clone());
        self.inspect_target = Some(app);
        self.leftover = None;
        self.leftover_selected.clear();
        self.leftover_scanning = false;
        self.confirm_registry = false;
        self.confirm_force = false;
        cx.notify();
    }

    /// Scan what an uninstall left behind for the app in the modal.
    pub(crate) fn scan_leftovers_for(&mut self, app: InstalledApp, cx: &mut Context<Self>) {
        self.leftover = None;
        self.leftover_selected.clear();
        self.leftover_scanning = true;
        self.confirm_registry = false;
        self.leftover_task = Some(cx.spawn(async move |this, cx| {
            let report = cx
                .background_spawn(async move { scan_leftovers(&app) })
                .await;
            this.update(cx, |this, cx| {
                this.leftover_selected =
                    report.items.iter().map(|item| item.path.clone()).collect();
                this.leftover = Some(report);
                this.leftover_scanning = false;
                this.leftover_task = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Opening the uninstall dialog: nothing runs until the confirm step.
    pub(crate) fn begin_uninstall(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(app) = self.apps.iter().find(|app| app.id == id).cloned() else {
            return;
        };
        self.begin_uninstall_entry(app, cx);
    }

    pub(crate) fn begin_uninstall_entry(&mut self, app: InstalledApp, cx: &mut Context<Self>) {
        self.app_active = None;
        self.inspect_target = None;
        self.leftover = None;
        self.leftover_selected.clear();
        self.leftover_failed.clear();
        self.leftover_holders.clear();
        self.leftover_holder_by_path.clear();
        self.confirm_force = false;
        self.confirm_registry = false;
        self.wizard = Some(UninstallWizard {
            app,
            step: UninstallStep::Confirm,
            scan_after: true,
            auto_remove: false,
            mode: self.leftover_mode,
            summary: String::new(),
            quarantined: 0,
            deleted: 0,
            batch: None,
            failed: 0,
            bytes: 0,
            scanned: false,
        });
        cx.notify();
    }

    fn close_wizard(&mut self, cx: &mut Context<Self>) {
        self.wizard = None;
        self.leftover = None;
        self.leftover_selected.clear();
        self.leftover_scanning = false;
        self.leftover_deleting = false;
        cx.notify();
    }

    fn set_wizard_mode(&mut self, mode: ScanMode, cx: &mut Context<Self>) {
        self.leftover_mode = mode;
        if let Some(wizard) = self.wizard.as_mut() {
            wizard.mode = mode;
        }
        cx.notify();
    }

    fn start_wizard_uninstall(&mut self, cx: &mut Context<Self>) {
        let Some(wizard) = self.wizard.as_mut() else {
            return;
        };
        // Silent first: when the vendor offers a quiet switch the
        // user should not have to click through its own wizard.
        let Some(command) = wizard.app.uninstall_command(true) else {
            self.notice = Some("No uninstaller is registered for that app".to_string());
            cx.notify();
            return;
        };
        let app = wizard.app.clone();
        let probe = app.clone();
        wizard.step = UninstallStep::Running;
        self.app_task = Some(cx.spawn(async move |this, cx| {
            let (ran, gone) = cx
                .background_spawn(async move {
                    let ran = dfe_vfs::run_uninstaller(&command);
                    if !ran {
                        return (false, false);
                    }
                    // The bootstrap can exit before files and keys are gone.
                    for _ in 0..120 {
                        if !dfe_vfs::app_is_registered(&probe) {
                            return (true, true);
                        }
                        std::thread::sleep(Duration::from_secs(1));
                    }
                    (true, false)
                })
                .await;
            this.update(cx, |this, cx| {
                this.app_task = None;
                this.refresh_apps(cx);
                if !ran {
                    this.notice =
                        Some(format!("{}'s uninstaller did not finish cleanly", app.name));
                }
                if gone || !app_still_installed(this, &app) {
                    this.wizard_after_uninstall(cx);
                    return;
                }
                if let Some(wizard) = this.wizard.as_mut() {
                    wizard.step = UninstallStep::StillInstalled;
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn wizard_after_uninstall(&mut self, cx: &mut Context<Self>) {
        let Some(wizard) = self.wizard.as_mut() else {
            return;
        };
        wizard.summary = format!("{} was uninstalled.", wizard.app.name);
        if !wizard.scan_after {
            wizard.step = UninstallStep::Done;
            cx.notify();
            return;
        }
        wizard.step = UninstallStep::Review;
        self.wizard_scan(cx);
        cx.notify();
    }

    /// Scan with the chosen depth: only what that depth reports is shown, and
    /// only Certain/Likely matches are pre-selected.
    fn wizard_scan(&mut self, cx: &mut Context<Self>) {
        let Some(wizard) = self.wizard.as_ref() else {
            return;
        };
        let app = wizard.app.clone();
        let mode = wizard.mode;
        self.leftover = None;
        self.leftover_selected.clear();
        self.leftover_scanning = true;
        self.leftover_task = Some(cx.spawn(async move |this, cx| {
            let report = cx
                .background_spawn(async move { scan_leftovers(&app) })
                .await;
            this.update(cx, |this, cx| {
                let minimum = mode.minimum_confidence();
                let mut items: Vec<Leftover> = report
                    .items
                    .into_iter()
                    .filter(|item| item.confidence >= minimum)
                    .collect();
                items.sort_by(|a, b| {
                    b.confidence
                        .cmp(&a.confidence)
                        .then_with(|| b.size.cmp(&a.size))
                        .then_with(|| a.path.cmp(&b.path))
                });
                let total_size = items.iter().map(|item| item.size).sum();
                let filtered = dfe_core::LeftoverReport {
                    app_id: report.app_id,
                    app_name: report.app_name,
                    items,
                    total_size,
                };
                this.leftover_selected = filtered
                    .items
                    .iter()
                    .filter(|item| item.confidence >= 60)
                    .map(|item| item.path.clone())
                    .collect();
                this.leftover = Some(filtered);
                this.leftover_scanning = false;
                this.leftover_task = None;
                let auto_remove = this
                    .wizard
                    .as_mut()
                    .map(|wizard| {
                        wizard.scanned = true;
                        wizard.auto_remove
                    })
                    .unwrap_or(false);
                if auto_remove {
                    this.wizard_remove(false, cx);
                    return;
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn wizard_remove(&mut self, permanent: bool, cx: &mut Context<Self>) {
        let Some(report) = self.leftover.clone() else {
            self.close_wizard(cx);
            return;
        };
        let chosen: Vec<Leftover> = report
            .items
            .iter()
            .filter(|item| self.leftover_selected.contains(&item.path))
            .cloned()
            .collect();
        if chosen.is_empty() {
            self.close_wizard(cx);
            return;
        }
        let bytes: u64 = chosen.iter().map(|item| item.size).sum();
        self.leftover_deleting = true;
        self.leftover_task = Some(cx.spawn(async move |this, cx| {
            let (moved, failed, batch) = cx
                .background_spawn(async move {
                    use dfe_vfs::quarantine::{QuarantineItem, QuarantineKind};

                    let mut items = Vec::new();
                    for item in chosen {
                        match item.kind {
                            LeftoverKind::File if std::path::Path::new(&item.path).exists() => {
                                items.push(QuarantineItem {
                                    path: item.path,
                                    kind: QuarantineKind::File,
                                });
                            }
                            LeftoverKind::Registry => items.push(QuarantineItem {
                                path: item.path,
                                kind: QuarantineKind::Registry,
                            }),
                            _ => {}
                        }
                    }
                    match dfe_vfs::quarantine::quarantine(&items) {
                        Ok(batch) => {
                            let id = batch.id.clone();
                            if permanent {
                                // Quarantine first, then throw the batch away:
                                // a failed delete leaves a restorable batch.
                                match dfe_vfs::quarantine::delete_batch(&id) {
                                    Ok(()) => (batch.items, Vec::new(), None),
                                    Err(error) => (batch.items, vec![error], Some(id)),
                                }
                            } else {
                                (batch.items, Vec::new(), Some(id))
                            }
                        }
                        Err(error) => (0, vec![error], None),
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                this.leftover_deleting = false;
                this.leftover_task = None;
                this.quarantine_batches = dfe_vfs::quarantine::list_batches();
                this.wizard_after_removal(moved, failed.len(), bytes, permanent, batch, cx);
            })
            .ok();
        }));
        cx.notify();
    }

    fn wizard_after_removal(
        &mut self,
        moved: usize,
        failed: usize,
        bytes: u64,
        permanent: bool,
        batch: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.leftover = None;
        self.leftover_selected.clear();
        let deleted = if permanent && failed == 0 { moved } else { 0 };
        let quarantined = moved.saturating_sub(deleted);
        if let Some(wizard) = self.wizard.as_mut() {
            wizard.step = UninstallStep::Done;
            wizard.deleted = deleted;
            wizard.quarantined = quarantined;
            wizard.batch = batch;
            wizard.failed = failed;
            wizard.bytes = bytes;
        }
        self.notice = Some(match (moved, failed) {
            (0, 0) if permanent => "Nothing was deleted".to_string(),
            (0, 0) => "Nothing was quarantined".to_string(),
            (0, failed) if permanent => {
                format!("{failed} item(s) could not be deleted")
            }
            (0, failed) => format!("{failed} item(s) could not be moved to Quarantine"),
            (moved, 0) if permanent => format!("{moved} item(s) deleted permanently"),
            (moved, 0) => format!("{moved} item(s) moved to Quarantine"),
            (moved, failed) if permanent => {
                format!("{moved} item(s) deleted · {failed} left in Quarantine")
            }
            (moved, failed) => {
                format!("{moved} item(s) moved to Quarantine · {failed} failed")
            }
        });
        cx.notify();
    }

    fn wizard_action(&mut self, action: WizardAction, cx: &mut Context<Self>) {
        match action {
            WizardAction::Start => self.start_wizard_uninstall(cx),
            WizardAction::Cancel | WizardAction::Close => self.close_wizard(cx),
            WizardAction::ForceRemove => {
                if let Some(app) = self.wizard.as_ref().map(|wizard| wizard.app.clone()) {
                    self.force_remove_app(app.id, cx);
                }
            }
            WizardAction::Quarantine => self.wizard_remove(false, cx),
            WizardAction::Delete => self.wizard_remove(true, cx),
            WizardAction::DeleteBatch => {
                let id = self.wizard.as_ref().and_then(|wizard| wizard.batch.clone());
                if let Some(id) = id {
                    let message = match dfe_vfs::quarantine::delete_batch(&id) {
                        Ok(()) => {
                            if let Some(wizard) = self.wizard.as_mut() {
                                wizard.deleted = wizard.quarantined;
                                wizard.quarantined = 0;
                                wizard.batch = None;
                            }
                            "Quarantined items deleted - space freed".to_string()
                        }
                        Err(error) => format!("Could not delete the batch: {error}"),
                    };
                    self.notice = Some(message);
                    self.quarantine_batches = dfe_vfs::quarantine::list_batches();
                    cx.notify();
                }
            }
            WizardAction::Scan => {
                if let Some(wizard) = self.wizard.as_mut() {
                    wizard.step = UninstallStep::Review;
                }
                self.wizard_scan(cx);
            }
            WizardAction::CheckAgain => {
                if let Some(app) = self.wizard.as_ref().map(|wizard| wizard.app.clone()) {
                    self.refresh_apps(cx);
                    if app_still_installed(self, &app) {
                        self.notice = Some(format!("{} is still installed", app.name));
                        cx.notify();
                    } else {
                        self.wizard_after_uninstall(cx);
                    }
                }
            }
            WizardAction::SelectAll => {
                let all: Vec<String> = self
                    .leftover
                    .as_ref()
                    .map(|report| report.items.iter().map(|item| item.path.clone()).collect())
                    .unwrap_or_default();
                if all.iter().all(|path| self.leftover_selected.contains(path)) {
                    self.leftover_selected.clear();
                } else {
                    self.leftover_selected = all.into_iter().collect();
                }
                cx.notify();
            }
        }
    }

    fn wizard_button(
        &mut self,
        id: &'static str,
        label: String,
        icon: &'static [u8],
        primary: bool,
        enabled: bool,
        action: WizardAction,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let foreground = if primary {
            if enabled {
                theme::on_accent()
            } else {
                theme::faint()
            }
        } else {
            theme::muted()
        };
        let mut button = div()
            .id(id)
            .h(px(28.))
            .px_3()
            .rounded_full()
            .flex()
            .items_center()
            .gap_1()
            .text_size(px(theme::FONT_UI))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(foreground));
        button = if primary {
            button.bg(rgb(if enabled {
                theme::accent()
            } else {
                theme::border_soft()
            }))
        } else {
            button
                .bg(rgba(theme::border_soft()))
                .hover(|style| style.bg(rgba(theme::hover_strong())))
        };
        if enabled {
            button = button.cursor_pointer().on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    this.wizard_action(action, cx);
                },
            ));
        }
        button
            .child(icons::icon(icon, 13., foreground))
            .child(label)
    }

    pub(crate) fn force_remove_app(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(app) = self.apps.iter().find(|app| app.id == id).cloned() else {
            return;
        };
        if let Some(reason) = dfe_vfs::protected_reason(&app) {
            self.notice = Some(format!("{} is protected: {reason}", app.name));
            cx.notify();
            return;
        }
        if self.app_task.is_some() {
            self.notice = Some("An uninstall is already running".to_string());
            cx.notify();
            return;
        }
        if !self.confirm_force {
            self.confirm_force = true;
            self.notice = Some(format!(
                "Force-removing {} deletes its files and matching registry keys - click again to confirm",
                app.name
            ));
            cx.notify();
            return;
        }
        self.confirm_force = false;
        self.leftover = None;
        self.app_task = Some(cx.spawn(async move |this, cx| {
            let moved = cx
                .background_spawn(async move {
                    use dfe_vfs::quarantine::{QuarantineItem, QuarantineKind};

                    let mut items = Vec::new();
                    if let Some(location) = app.install_location.clone() {
                        if removable_location(&location) && std::path::Path::new(&location).exists()
                        {
                            items.push(QuarantineItem {
                                path: location,
                                kind: QuarantineKind::File,
                            });
                        }
                    }
                    let report = scan_leftovers(&app);
                    for item in report
                        .items
                        .iter()
                        .filter(|item| item.kind == LeftoverKind::Registry && item.confidence >= 70)
                    {
                        items.push(QuarantineItem {
                            path: item.path.clone(),
                            kind: QuarantineKind::Registry,
                        });
                    }
                    // The Uninstall entry itself goes too, or the row stays.
                    if let Some(key) = dfe_vfs::apps::uninstall_registry_key(&app) {
                        items.push(QuarantineItem {
                            path: key,
                            kind: QuarantineKind::Registry,
                        });
                    }
                    dfe_vfs::quarantine::quarantine(&items)
                })
                .await;
            this.update(cx, |this, cx| {
                this.notice = Some(match moved {
                    Ok(batch) => format!("{} item(s) moved to Quarantine", batch.items),
                    Err(error) => format!("Force remove failed: {error}"),
                });
                this.quarantine_batches = dfe_vfs::quarantine::list_batches();
                this.refresh_apps(cx);
                this.wizard = None;
                this.close_leftover(cx);
            })
            .ok();
        }));
        cx.notify();
    }

    pub(crate) fn delete_selected_leftovers(&mut self, cx: &mut Context<Self>) {
        let Some(report) = self.leftover.clone() else {
            return;
        };
        let chosen: Vec<dfe_core::Leftover> = report
            .items
            .iter()
            .filter(|item| self.leftover_selected.contains(&item.path))
            .cloned()
            .collect();
        if chosen.is_empty() {
            return;
        }
        let keys: Vec<String> = chosen
            .iter()
            .filter(|item| item.kind == LeftoverKind::Registry)
            .map(|item| item.path.clone())
            .collect();
        if !keys.is_empty() && !self.confirm_registry {
            self.confirm_registry = true;
            self.notice = Some("Registry keys will be deleted on the next click".to_string());
            cx.notify();
            return;
        }
        let files: Vec<String> = chosen
            .iter()
            .filter(|item| item.kind == LeftoverKind::File)
            .map(|item| item.path.clone())
            .collect();
        self.confirm_registry = false;
        self.leftover_deleting = true;
        self.leftover_task = Some(cx.spawn(async move |this, cx| {
            let (files_ok, failed, holder_map) = cx
                .background_spawn(async move {
                    use dfe_vfs::quarantine::{QuarantineItem, QuarantineKind};

                    let mut items = Vec::new();
                    for path in files {
                        if std::path::Path::new(&path).exists() {
                            items.push(QuarantineItem {
                                path,
                                kind: QuarantineKind::File,
                            });
                        }
                    }
                    for key in keys {
                        items.push(QuarantineItem {
                            path: key,
                            kind: QuarantineKind::Registry,
                        });
                    }
                    // The outcome names the individual items that stayed
                    // behind, so a locked row can say what is holding it.
                    let outcome = dfe_vfs::quarantine::quarantine_report(&items);
                    let failed = outcome.failed_paths();
                    let mut holder_map = std::collections::HashMap::new();
                    for path in failed.iter() {
                        let holders = dfe_vfs::file_holders(std::slice::from_ref(path));
                        holder_map.insert(path.clone(), holders);
                    }
                    let moved = outcome.batch.map(|batch| batch.items as u64).unwrap_or(0);
                    (moved, failed, holder_map)
                })
                .await;
            this.update(cx, |this, cx| {
                this.leftover_deleting = false;
                let mut holders: Vec<String> = Vec::new();
                for names in holder_map.values() {
                    for name in names {
                        if !holders.contains(name) {
                            holders.push(name.clone());
                        }
                    }
                }
                this.notice = Some(if failed.is_empty() {
                    if files_ok == 0 {
                        "Nothing was left to move".to_string()
                    } else {
                        format!("Moved {files_ok} item(s) to Quarantine")
                    }
                } else if holders.is_empty() {
                    format!(
                        "Moved {files_ok} item(s) to Quarantine · {} failed - close the app and retry",
                        failed.len()
                    )
                } else {
                    format!(
                        "Moved {files_ok} item(s) to Quarantine · {} failed, held by {} - close it and retry",
                        failed.len(),
                        holders.join(", ")
                    )
                });
                this.quarantine_batches = dfe_vfs::quarantine::list_batches();
                if failed.is_empty() {
                    // Nothing left to review: get out of the way.
                    this.close_leftover(cx);
                } else {
                    this.leftover_failed = failed.into_iter().collect();
                    this.leftover_holders = holders;
                    this.leftover_holder_by_path = holder_map;
                    if let Some(target) = this.inspect_target.clone() {
                        this.scan_leftovers_for(target, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Retry only the items that failed: here when this process already has
    /// administrator rights, otherwise by relaunching elevated.
    fn retry_failed_leftovers(&mut self, cx: &mut Context<Self>) {
        if self.leftover_failed.is_empty() {
            return;
        }
        if !dfe_vfs::is_elevated() {
            self.restart_elevated(cx);
            return;
        }
        self.leftover_selected = self.leftover_failed.clone();
        // The registry delete was already confirmed on the first attempt.
        self.confirm_registry = true;
        self.delete_selected_leftovers(cx);
    }

    pub(crate) fn uninstall_wizard_modal(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(step) = self.wizard.as_ref().map(|wizard| wizard.step) else {
            return div().id("wizard-empty");
        };
        let app = self
            .wizard
            .as_ref()
            .map(|wizard| wizard.app.clone())
            .unwrap();
        let closable = matches!(step, UninstallStep::Confirm | UninstallStep::Done);
        let publisher = app
            .publisher
            .clone()
            .unwrap_or_else(|| "Unknown publisher".into());
        let version = app.version.clone().unwrap_or_else(|| "no version".into());
        let scope = match app.scope {
            InstallScope::Machine => "machine",
            InstallScope::User => "current user",
        };
        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .child(self.app_icon_tile(
                &app,
                28.,
                theme::folder_periwinkle(),
                theme::on_folder_periwinkle(),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(theme::FONT_TINY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::accent()))
                    .child(format!("UNINSTALL · {}", app.name.to_uppercase())),
            )
            .when(closable, |row| {
                row.child(
                    div()
                        .id("wizard-close")
                        .size(px(20.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgba(theme::hover_strong())))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.close_wizard(cx);
                        }))
                        .child(icons::icon(icons::X, 11., theme::muted())),
                )
            });
        let meta = div()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(
                div()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::muted()))
                    .child(format!("{publisher} · {version} · {scope}")),
            )
            .when_some(app.install_location.clone(), |column, location| {
                column.child(mono_line(format!("install:  {location}")))
            });
        let body = match step {
            UninstallStep::Confirm => self.wizard_confirm(&app, cx),
            UninstallStep::Running => self.wizard_running(&app),
            UninstallStep::StillInstalled => self.wizard_still(&app, cx),
            UninstallStep::Review => self.wizard_review(&app, cx),
            UninstallStep::Done => self.wizard_done(&app, cx),
        };
        div()
            .id("wizard-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme::scrim()))
            .when(closable, |scrim| {
                scrim.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.close_wizard(cx);
                }))
            })
            .child(
                div()
                    .id("wizard-panel")
                    .w(px(640.))
                    .max_h(relative(0.86))
                    .overflow_y_scroll()
                    .scrollbar_width(px(8.))
                    .rounded(px(theme::RADIUS_XL))
                    .shadow_lg()
                    .border_1()
                    .border_color(rgba(theme::border()))
                    .bg(rgb(theme::window()))
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                    .child(header)
                    .child(meta)
                    .child(body),
            )
    }

    fn wizard_confirm(&mut self, app: &InstalledApp, cx: &mut Context<Self>) -> Div {
        let (scan_after, auto_remove, mode) = self
            .wizard
            .as_ref()
            .map(|wizard| (wizard.scan_after, wizard.auto_remove, wizard.mode))
            .unwrap_or((true, false, ScanMode::Moderate));
        let broken = app_is_broken(app);
        let command = app
            .uninstall_command(false)
            .unwrap_or_else(|| "No uninstaller registered".to_string());
        let mut column = div().flex().flex_col().gap_3().pt_2().child(
            div()
                .text_size(px(theme::FONT_META))
                .text_color(rgb(theme::muted()))
                .child(if broken {
                    "Its own uninstaller is missing or unreadable. Force remove sends the app folder and its leftovers to Quarantine, where they can be restored."
                        .to_string()
                } else {
                    format!(
                        "This runs {}'s own uninstaller. Leave its questions at their defaults unless you know better.",
                        app.name
                    )
                }),
        );
        if !broken {
            column = column.child(mono_line(format!("uninstall:  {command}")));
        }
        if !broken {
            column = column.child(
                div()
                    .id("wizard-scan-after")
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(wizard) = this.wizard.as_mut() {
                            wizard.scan_after = !wizard.scan_after;
                        }
                        cx.notify();
                    }))
                    .child(wizard_check(scan_after))
                    .child(
                        div()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::muted()))
                            .child("Scan for leftover files after uninstalling"),
                    ),
            );
            if scan_after {
                column = column.child(
                    div()
                        .id("wizard-auto-remove")
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if let Some(wizard) = this.wizard.as_mut() {
                                wizard.auto_remove = !wizard.auto_remove;
                            }
                            cx.notify();
                        }))
                        .child(wizard_check(auto_remove))
                        .child(
                            div()
                                .text_size(px(theme::FONT_UI))
                                .text_color(rgb(theme::muted()))
                                .child("Quarantine likely leftovers without asking"),
                        ),
                );
            }
            let modes =
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .children(ScanMode::ALL.iter().enumerate().map(|(index, option)| {
                        let option = *option;
                        let selected = option == mode;
                        div()
                            .id(("wizard-mode", index))
                            .h(px(26.))
                            .px_3()
                            .rounded_full()
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(theme::FONT_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(if selected {
                                theme::accent()
                            } else {
                                theme::muted()
                            }))
                            .bg(rgba(if selected {
                                theme::accent_wash()
                            } else {
                                0x00000000
                            }))
                            .hover(|style| style.bg(rgba(theme::hover())))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.set_wizard_mode(option, cx);
                            }))
                            .child(option.label())
                    }));
            column = column
                .child(
                    div()
                        .pt_1()
                        .text_size(px(theme::FONT_TINY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::muted()))
                        .child("LEFTOVER SCAN"),
                )
                .child(modes)
                .child(
                    div()
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::faint()))
                        .child(mode.hint()),
                );
        }
        let cancel = self.wizard_button(
            "wizard-cancel",
            "Cancel".to_string(),
            icons::X,
            false,
            true,
            WizardAction::Cancel,
            cx,
        );
        let action = if broken {
            self.wizard_button(
                "wizard-force",
                "Force remove".to_string(),
                icons::SHIELD_ALERT,
                true,
                true,
                WizardAction::ForceRemove,
                cx,
            )
        } else {
            self.wizard_button(
                "wizard-start",
                format!("Uninstall {}", app.name),
                icons::TRASH_2,
                true,
                app.uninstall_command(false).is_some(),
                WizardAction::Start,
                cx,
            )
        };
        column.child(
            div()
                .pt_1()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1())
                .child(cancel)
                .child(action),
        )
    }

    fn wizard_running(&mut self, app: &InstalledApp) -> Div {
        let command = app
            .uninstall_command(false)
            .unwrap_or_else(|| "No uninstaller registered".to_string());
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .py_5()
            .child(
                div()
                    .with_animation(
                        "wizard-running-pulse",
                        Animation::new(millis(900)).repeat(),
                        |icon, delta| icon.opacity(0.35 + 0.65 * delta),
                    )
                    .child(icons::icon(icons::TRASH_2, 22., theme::accent())),
            )
            .child(
                div()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::text()))
                    .child("Running the native uninstaller…"),
            )
            .child(mono_line(command))
            .child(
                div()
                    .max_w(px(420.))
                    .text_center()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::faint()))
                    .child("This can take a minute. If it opens its own window, finish it there."),
            )
    }

    fn wizard_still(&mut self, app: &InstalledApp, cx: &mut Context<Self>) -> Div {
        let check = self.wizard_button(
            "wizard-check-again",
            "Check again".to_string(),
            icons::SEARCH,
            true,
            true,
            WizardAction::CheckAgain,
            cx,
        );
        let close = self.wizard_button(
            "wizard-still-close",
            "Close".to_string(),
            icons::X,
            false,
            true,
            WizardAction::Close,
            cx,
        );
        div()
            .flex()
            .flex_col()
            .gap_3()
            .pt_2()
            .child(
                div()
                    .rounded(px(theme::RADIUS_MD))
                    .bg(rgb(theme::folder_amber()))
                    .px_3()
                    .py_2()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::on_folder_amber()))
                    .child(format!("{} is still installed.", app.name)),
            )
            .child(
                div()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::muted()))
                    .child("Its uninstaller exited, but Windows still lists the app. Finish its own window if one is open, then check again. The leftover review opens only once the app is gone."),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1())
                    .child(close)
                    .child(check),
            )
    }

    fn wizard_review(&mut self, app: &InstalledApp, cx: &mut Context<Self>) -> Div {
        let report = self.leftover.clone();
        let scanning = self.leftover_scanning;
        let deleting = self.leftover_deleting;
        let selected_count = report
            .as_ref()
            .map(|report| {
                report
                    .items
                    .iter()
                    .filter(|item| self.leftover_selected.contains(&item.path))
                    .count()
            })
            .unwrap_or(0);
        let selected_bytes: u64 = report
            .as_ref()
            .map(|report| {
                report
                    .items
                    .iter()
                    .filter(|item| self.leftover_selected.contains(&item.path))
                    .map(|item| item.size)
                    .sum()
            })
            .unwrap_or(0);
        let all_selected = report
            .as_ref()
            .map(|report| {
                !report.items.is_empty()
                    && report
                        .items
                        .iter()
                        .all(|item| self.leftover_selected.contains(&item.path))
            })
            .unwrap_or(false);
        let mode = self
            .wizard
            .as_ref()
            .map(|wizard| wizard.mode)
            .unwrap_or_default();
        let mut column = div().flex().flex_col().gap_2().pt_1().child(
            div()
                .text_size(px(theme::FONT_META))
                .text_color(rgb(theme::muted()))
                .child(format!(
                    "{} is gone. These are the files and keys it left behind.",
                    app.name
                )),
        );
        if scanning {
            column = column.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .py_3()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::muted()))
                    .child(
                        div()
                            .with_animation(
                                "wizard-scan-pulse",
                                Animation::new(millis(800)).repeat(),
                                |icon, delta| icon.opacity(0.4 + 0.6 * delta),
                            )
                            .child(icons::icon(icons::SEARCH, 15., theme::accent())),
                    )
                    .child(format!("Scanning leftovers ({})…", mode.label())),
            );
        } else if let Some(report) = &report {
            if report.items.is_empty() {
                column = column.child(
                    div()
                        .py_3()
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::muted()))
                        .child("Nothing left behind."),
                );
            } else {
                column = column.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(theme::FONT_TINY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::accent()))
                                .child(format!("LEFTOVERS · {} ITEMS", report.items.len())),
                        )
                        .child(
                            div()
                                .font_features(ui::tnum())
                                .text_size(px(theme::FONT_TINY))
                                .text_color(rgb(theme::muted()))
                                .child(format!(
                                    "{selected_count} selected · {}",
                                    format_bytes(selected_bytes)
                                )),
                        ),
                );
                column = column.child(
                    div()
                        .id("wizard-leftover-list")
                        .max_h(px(260.))
                        .overflow_y_scroll()
                        .scrollbar_width(px(8.))
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .children(LeftoverTier::all().into_iter().flat_map(|tier| {
                            let mut rows: Vec<AnyElement> = Vec::new();
                            let items: Vec<&Leftover> = report
                                .items
                                .iter()
                                .filter(|item| item.tier() == tier)
                                .collect();
                            if !items.is_empty() {
                                rows.push(
                                    div()
                                        .pt_1()
                                        .text_size(px(theme::FONT_TINY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(tier_colour(tier)))
                                        .child(format!(
                                            "{} · {}",
                                            tier.label().to_uppercase(),
                                            items.len()
                                        ))
                                        .into_any_element(),
                                );
                                for item in items {
                                    rows.push(
                                        self.wizard_leftover_row(item, cx).into_any_element(),
                                    );
                                }
                            }
                            rows
                        })),
                );
                column = column.child(
                    div()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::faint()))
                        .child("Possible matches are never removed unless you tick them."),
                );
            }
        }
        let select_label = if all_selected {
            "Select none"
        } else {
            "Select all"
        };
        let select = self.wizard_button(
            "wizard-select-all",
            select_label.to_string(),
            icons::CHECK,
            false,
            !scanning,
            WizardAction::SelectAll,
            cx,
        );
        let skip = self.wizard_button(
            "wizard-skip",
            "Skip".to_string(),
            icons::X,
            false,
            !deleting,
            WizardAction::Close,
            cx,
        );
        let delete = self.wizard_button(
            "wizard-delete",
            if deleting {
                "Deleting…".to_string()
            } else {
                format!("Delete selected ({selected_count})")
            },
            icons::TRASH_2,
            false,
            selected_count > 0 && !deleting && !scanning,
            WizardAction::Delete,
            cx,
        );
        let quarantine = self.wizard_button(
            "wizard-quarantine",
            if deleting {
                "Moving to Quarantine…".to_string()
            } else {
                format!("Quarantine selected ({selected_count})")
            },
            icons::SHIELD_ALERT,
            true,
            selected_count > 0 && !deleting && !scanning,
            WizardAction::Quarantine,
            cx,
        );
        column.child(
            div()
                .pt_1()
                .flex()
                .items_center()
                .gap_2()
                .child(select)
                .child(div().flex_1())
                .child(skip)
                .child(delete)
                .child(quarantine),
        )
    }

    fn wizard_leftover_row(&mut self, item: &Leftover, cx: &mut Context<Self>) -> Stateful<Div> {
        let checked = self.leftover_selected.contains(&item.path);
        let failed = self.leftover_failed.contains(&item.path);
        let toggle = item.path.clone();
        let row = div()
            .id(item.path.clone())
            .h(px(26.))
            .px_1()
            .rounded(px(theme::RADIUS_XS))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .hover(|style| style.bg(rgba(theme::hover())))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if !this.leftover_selected.remove(&toggle) {
                    this.leftover_selected.insert(toggle.clone());
                }
                cx.notify();
            }))
            .child(wizard_check(checked))
            .child(icons::icon(
                if item.kind == LeftoverKind::Registry {
                    icons::DATABASE
                } else {
                    icons::FOLDER
                },
                12.,
                theme::faint(),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::muted()))
                    .child(item.path.clone()),
            )
            .when(item.kind == LeftoverKind::File, |row| {
                row.child(
                    div()
                        .font_features(ui::tnum())
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::faint()))
                        .child(format_bytes(item.size)),
                )
            })
            .child(confidence_badge(item.confidence));
        row.when(failed, |row| {
            row.child(
                div()
                    .flex_none()
                    .rounded_full()
                    .px_1p5()
                    .py_0p5()
                    .bg(rgb(theme::folder_rose()))
                    .text_size(px(theme::FONT_TINY))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme::on_folder_rose()))
                    .child("Failed"),
            )
        })
    }

    fn wizard_done(&mut self, app: &InstalledApp, cx: &mut Context<Self>) -> Div {
        let (quarantined, deleted, failed, bytes, scanned) = self
            .wizard
            .as_ref()
            .map(|wizard| {
                (
                    wizard.quarantined,
                    wizard.deleted,
                    wizard.failed,
                    wizard.bytes,
                    wizard.scanned,
                )
            })
            .unwrap_or((0, 0, 0, 0, false));
        let scan = self.wizard_button(
            "wizard-done-scan",
            "Scan leftovers".to_string(),
            icons::SEARCH,
            false,
            scanned == false,
            WizardAction::Scan,
            cx,
        );
        let purge = self.wizard_button(
            "wizard-purge",
            "Delete quarantined items".to_string(),
            icons::TRASH_2,
            false,
            quarantined > 0,
            WizardAction::DeleteBatch,
            cx,
        );
        let done = self.wizard_button(
            "wizard-done",
            "Done".to_string(),
            icons::CHECK,
            true,
            true,
            WizardAction::Close,
            cx,
        );
        div()
            .flex()
            .flex_col()
            .gap_3()
            .pt_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .size(px(26.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(theme::accent()))
                            .child(icons::icon(icons::CHECK, 14., theme::on_accent())),
                    )
                    .child(
                        div()
                            .text_size(px(theme::FONT_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::text()))
                            .child(format!("{} was uninstalled.", app.name)),
                    ),
            )
            .when(quarantined > 0, |column| {
                column.child(
                    div()
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::muted()))
                        .child(format!(
                            "{quarantined} item(s) · {} moved to Quarantine. They still use disk space until the batch is deleted.",
                            format_bytes(bytes)
                        )),
                )
            })
            .when(deleted > 0, |column| {
                column.child(
                    div()
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::muted()))
                        .child(format!(
                            "{deleted} item(s) · {} deleted permanently.",
                            format_bytes(bytes)
                        )),
                )
            })
            .when(failed > 0, |column| {
                column.child(
                    div()
                        .rounded(px(theme::RADIUS_MD))
                        .bg(rgb(theme::folder_amber()))
                        .px_3()
                        .py_2()
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::on_folder_amber()))
                        .child(format!(
                            "{failed} item(s) could not be moved. They are still on disk and stay listed in Inspect."
                        )),
                )
            })
            .when(!scanned, |column| {
                column.child(
                    div()
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::faint()))
                        .child("No leftover scan was run."),
                )
            })
            .child(
                div()
                    .pt_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1())
                    .child(purge)
                    .child(scan)
                    .child(done),
            )
    }

    /// A program's real icon when it has one, otherwise its lettered tile.
    pub(crate) fn app_icon_tile(&self, app: &InstalledApp, size: f32, tone: u32, ink: u32) -> Div {
        match self.app_icons.get(&app.id) {
            // Real icons keep their own transparent background; no tile
            // colour behind them.
            Some(icon) => div()
                .size(px(size))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(img(icon.clone()).w(px(size)).h(px(size))),
            None => div()
                .size(px(size))
                .flex_none()
                .rounded(px(theme::RADIUS_LG))
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .bg(rgb(tone))
                .child(icons::icon(icons::PACKAGE, size * 0.5, ink)),
        }
    }

    pub(crate) fn app_row(
        &mut self,
        app: &InstalledApp,
        index: usize,
        selected: bool,
        active: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (tone, ink) = app_tone(index);
        let measured = self.app_sizes.get(&app.id).copied();
        let meta = app_meta(app, measured);
        let name = app.name.clone();
        let row_id = app.id.clone();
        let check_id = app.id.clone();
        let inspect_id = app.id.clone();
        let uninstall_id = app.id.clone();
        let protected = dfe_vfs::protected_reason(app);
        let can_uninstall = (app.uninstall_string.is_some()
            || app.quiet_uninstall_string.is_some())
            && protected.is_none();
        let broken = app_is_broken(app);
        let running = app
            .install_location
            .as_deref()
            .map(|location| dfe_vfs::app_is_running(location, &self.running_paths))
            .unwrap_or(false);

        div()
            .id(("app-row", index))
            .rounded(px(theme::RADIUS_XL))
            .border_1()
            .border_color(if selected || active {
                rgba(theme::accent_alpha(0x40))
            } else {
                rgba(theme::border_soft())
            })
            .bg(if selected {
                rgba(theme::accent_wash())
            } else {
                rgb(theme::window())
            })
            .p_4()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::raised_hover())))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.inspect_app(row_id.clone(), cx);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .min_w_0()
                    .child(
                        div()
                            .id(("app-check", index))
                            .size(px(18.))
                            .rounded(px(theme::RADIUS_XS))
                            .border_1()
                            .border_color(if selected {
                                rgb(theme::accent())
                            } else {
                                rgba(theme::border_strong())
                            })
                            .bg(if selected {
                                rgb(theme::accent())
                            } else {
                                rgba(0x00000000)
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                if let Some(position) =
                                    this.app_selection.iter().position(|id| id == &check_id)
                                {
                                    this.app_selection.remove(position);
                                } else {
                                    this.app_selection.push(check_id.clone());
                                }
                                cx.notify();
                            }))
                            .when(selected, |check| {
                                check.child(icons::icon(icons::CHECK, 12., theme::on_accent()))
                            }),
                    )
                    .child(self.app_icon_tile(app, 44., tone, ink))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(theme::FONT_TITLE))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::text()))
                                            .child(name),
                                    )
                                    .when(broken, |row| {
                                        row.child(tone_badge(
                                            "Broken",
                                            theme::folder_rose(),
                                            theme::on_folder_rose(),
                                        ))
                                    })
                                    .when(running, |row| {
                                        row.child(tone_badge(
                                            "Running",
                                            theme::folder_amber(),
                                            theme::on_folder_amber(),
                                        ))
                                    })
                                    .when_some(protected, |row, reason| {
                                        row.child(tone_badge(
                                            reason,
                                            theme::folder_periwinkle(),
                                            theme::on_folder_periwinkle(),
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(theme::FONT_META))
                                    .text_color(rgb(theme::muted()))
                                    .child(meta),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_none()
                    .child(
                        ui::pill_button(("app-inspect", index), "Inspect", icons::SEARCH).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.inspect_app(inspect_id.clone(), cx);
                            }),
                        ),
                    )
                    .child(
                        div()
                            .id(("app-uninstall", index))
                            .h(px(28.))
                            .px_3()
                            .rounded_full()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_size(px(theme::FONT_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .when(can_uninstall, |button| {
                                button
                                    .cursor_pointer()
                                    .text_color(rgb(theme::accent()))
                                    .bg(rgba(theme::accent_wash()))
                                    .hover(|style| style.bg(rgba(theme::accent_alpha(0x24))))
                                    .active(|style| style.opacity(0.8))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.begin_uninstall(uninstall_id.clone(), cx);
                                    }))
                            })
                            .when(!can_uninstall, |button| {
                                button
                                    .text_color(rgb(theme::faint()))
                                    .bg(rgba(theme::border_soft()))
                            })
                            .child(icons::icon(
                                icons::TRASH_2,
                                13.,
                                if can_uninstall {
                                    theme::accent()
                                } else {
                                    theme::faint()
                                },
                            ))
                            .child("Uninstall"),
                    ),
            )
    }

    fn apps_tab_row(&mut self, cx: &mut Context<Self>) -> Div {
        let system = self
            .apps
            .iter()
            .filter(|app| dfe_core::is_system_app(app))
            .count();
        let normal = self.apps.len().saturating_sub(system);
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .child(self.apps_tab_button(
                0,
                format!("Installed apps ({normal})"),
                self.apps_tab == AppsTab::Apps,
                AppsTab::Apps,
                cx,
            ))
            .child(self.apps_tab_button(
                1,
                format!("System apps ({system})"),
                self.apps_tab == AppsTab::System,
                AppsTab::System,
                cx,
            ))
            .child(self.apps_tab_button(
                2,
                if self.startup_loaded {
                    format!("Startup ({})", self.startup.len())
                } else {
                    "Startup".to_string()
                },
                self.apps_tab == AppsTab::Startup,
                AppsTab::Startup,
                cx,
            ))
            .child(div().flex_1())
            .when(self.apps_tab == AppsTab::System, |row| {
                row.child(
                    div()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::rose()))
                        .child("Removing these can break Windows or other apps"),
                )
            })
    }

    fn apps_tab_button(
        &mut self,
        index: usize,
        label: String,
        active: bool,
        tab: AppsTab,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(("apps-tab", index))
            .h(px(32.))
            .px_4()
            .rounded_full()
            .flex()
            .items_center()
            .cursor_pointer()
            .text_size(px(theme::FONT_UI))
            .font_weight(FontWeight::MEDIUM)
            .when(active, |button| {
                button
                    .bg(rgb(theme::accent()))
                    .text_color(rgb(theme::on_accent()))
            })
            .when(!active, |button| {
                button
                    .text_color(rgb(theme::muted()))
                    .hover(|style| style.bg(rgba(theme::hover())))
            })
            .active(|style| style.opacity(0.85))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.apps_tab = tab;
                if tab == AppsTab::Startup {
                    this.ensure_startup();
                }
                cx.notify();
            }))
            .child(label)
    }

    fn ensure_startup(&mut self) {
        if !self.startup_loaded {
            self.startup = dfe_vfs::startup_entries();
            self.startup_loaded = true;
        }
    }

    fn reload_startup(&mut self, cx: &mut Context<Self>) {
        self.startup = dfe_vfs::startup_entries();
        self.startup_loaded = true;
        cx.notify();
    }

    fn startup_list(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut list = div()
            .id("startup-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scrollbar_width(px(8.))
            .flex()
            .flex_col()
            .gap_2()
            .pb_3();
        if self.startup.is_empty() {
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .py_8()
                    .text_size(px(theme::FONT_BODY))
                    .text_color(rgb(theme::faint()))
                    .child(icons::icon(icons::TERMINAL, 24., theme::faint()))
                    .child("No startup entries found"),
            );
        }
        for (index, entry) in self.startup.clone().into_iter().enumerate() {
            let (tone, ink) = app_tone(index);
            let enabled = entry.enabled;
            let manageable = entry.manageable;
            let note = entry
                .note
                .clone()
                .unwrap_or_else(|| "Managed elsewhere".to_string());
            let removable = entry.clone();
            let toggle = entry.clone();

            // Only the Run keys and the Startup folders can be switched here.
            // Tasks, services and Store tasks say where they are switched.
            let actions = if manageable {
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id(("startup-toggle", index))
                            .h(px(28.))
                            .px_3()
                            .rounded_full()
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .text_size(px(theme::FONT_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(if enabled {
                                theme::emerald()
                            } else {
                                theme::muted()
                            }))
                            .bg(rgba(theme::border_soft()))
                            .hover(|style| style.opacity(0.9))
                            .active(|style| style.opacity(0.8))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                let target = !enabled;
                                match dfe_vfs::set_startup_enabled(&toggle, target) {
                                    Ok(()) => {
                                        if let Some(row) = this
                                            .startup
                                            .iter_mut()
                                            .find(|row| row.location == toggle.location)
                                        {
                                            row.enabled = target;
                                        }
                                        this.notice = Some(if target {
                                            "Startup entry enabled".to_string()
                                        } else {
                                            "Startup entry disabled".to_string()
                                        });
                                    }
                                    Err(error) => {
                                        this.notice = Some(format!(
                                            "Could not change startup entry: {error}"
                                        ));
                                    }
                                }
                                cx.notify();
                            }))
                            .child(icons::icon(
                                if enabled { icons::CHECK } else { icons::X },
                                13.,
                                if enabled {
                                    theme::emerald()
                                } else {
                                    theme::muted()
                                },
                            ))
                            .child(if enabled { "On" } else { "Off" }),
                    )
                    .child(
                        div()
                            .id(("startup-delete", index))
                            .h(px(28.))
                            .px_3()
                            .rounded_full()
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .text_size(px(theme::FONT_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::rose()))
                            .bg(rgb(theme::folder_rose()))
                            .hover(|style| style.opacity(0.9))
                            .active(|style| style.opacity(0.8))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                let location = removable.location.clone();
                                match dfe_vfs::delete_startup_entry(&removable) {
                                    Ok(()) => {
                                        this.startup.retain(|entry| entry.location != location);
                                        this.notice = Some("Startup entry removed".to_string());
                                    }
                                    Err(error) => {
                                        this.notice = Some(format!(
                                            "Could not remove startup entry: {error}"
                                        ));
                                    }
                                }
                                cx.notify();
                            }))
                            .child(icons::icon(icons::TRASH_2, 13., theme::rose()))
                            .child("Remove"),
                    )
            } else {
                div()
                    .flex_none()
                    .max_w(px(220.))
                    .rounded_full()
                    .px_3()
                    .py_1()
                    .bg(rgba(theme::border_soft()))
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::muted()))
                    .child(note)
            };

            list = list.child(
                div()
                    .id(("startup-row", index))
                    .rounded(px(theme::RADIUS_XL))
                    .bg(rgb(theme::window()))
                    .p_4()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .size(px(40.))
                            .flex_none()
                            .rounded(px(theme::RADIUS_LG))
                            .bg(rgb(tone))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icons::icon(icons::TERMINAL, 18., ink)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(theme::FONT_TITLE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::text()))
                                    .child(entry.name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::FONT_TINY))
                                    .text_color(rgb(theme::muted()))
                                    .child(entry.command.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .rounded_full()
                            .px_2()
                            .py_0p5()
                            .bg(rgba(theme::border_soft()))
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::faint()))
                            .child(entry.source.clone()),
                    )
                    .child(actions),
            );
        }
        list
    }

    pub(crate) fn app_chip_row(&mut self, cx: &mut Context<Self>) -> Div {
        let chips = [
            (AppChip::All, format!("All ({})", self.apps.len())),
            (AppChip::Large, "Large > 1 GB".to_string()),
            (AppChip::User, "Per-user".to_string()),
            (AppChip::Machine, "Machine-wide".to_string()),
        ];
        let mut row = div().flex_none().flex().items_center().gap_2();
        for (index, (chip, label)) in chips.into_iter().enumerate() {
            let active = self.apps_chip == chip;
            row = row.child(
                div()
                    .id(("app-chip", index))
                    .h(px(28.))
                    .px_3()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(theme::FONT_UI))
                    .font_weight(FontWeight::MEDIUM)
                    .when(active, |pill| {
                        pill.bg(rgb(theme::accent()))
                            .text_color(rgb(theme::on_accent()))
                    })
                    .when(!active, |pill| {
                        pill.border_1()
                            .border_color(rgba(theme::border()))
                            .text_color(rgb(theme::muted()))
                            .hover(|style| style.bg(rgba(theme::hover())))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.apps_chip = chip;
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        row
    }

    pub(crate) fn app_search(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let editing = self.apps_filter_editing;
        let empty = self.apps_filter.is_empty();
        let text = if empty {
            "Filter apps…".to_string()
        } else {
            self.apps_filter.clone()
        };
        div()
            .id("apps-search")
            .w(px(230.))
            .h(px(theme::ADDRESS_FIELD_H))
            .rounded_full()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .border_1()
            .border_color(if editing {
                rgba(theme::accent_alpha(0x66))
            } else {
                rgba(theme::border())
            })
            .bg(if editing {
                rgba(theme::accent_wash())
            } else {
                rgb(theme::raised())
            })
            .cursor_pointer()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.apps_filter_editing = true;
                cx.notify();
            }))
            .child(icons::icon(
                icons::SEARCH,
                15.,
                if editing {
                    theme::accent()
                } else {
                    theme::muted()
                },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(theme::FONT_BODY))
                    .text_color(if empty {
                        rgb(theme::faint())
                    } else {
                        rgb(theme::text())
                    })
                    .child(text),
            )
            .when(editing, |input| {
                input.child(div().w(px(1.)).h(px(14.)).bg(rgb(theme::accent())))
            })
            .when(!empty, |input| {
                input.child(
                    div()
                        .id("apps-search-clear")
                        .size(px(18.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgba(theme::hover_strong())))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.apps_filter.clear();
                            cx.notify();
                        }))
                        .child(icons::icon(icons::X, 12., theme::muted())),
                )
            })
    }

    pub(crate) fn batch_button(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let count = self.app_selection.len();
        div()
            .id("apps-batch")
            .h(px(theme::ADDRESS_FIELD_H))
            .px_4()
            .rounded_full()
            .flex()
            .items_center()
            .gap_2()
            .text_size(px(theme::FONT_UI))
            .font_weight(FontWeight::SEMIBOLD)
            .when(count > 0, |button| {
                button
                    .bg(rgb(theme::accent()))
                    .text_color(rgb(theme::on_accent()))
                    .cursor_pointer()
                    .hover(|style| style.opacity(0.9))
                    .active(|style| style.opacity(0.8))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let ids = this.app_selection.clone();
                        this.uninstall_ids(ids, cx);
                    }))
            })
            .when(count == 0, |button| {
                button
                    .bg(rgba(theme::border_soft()))
                    .text_color(rgb(theme::faint()))
            })
            .child(format!("Batch Remove ({count})"))
    }

    pub(crate) fn active_app_details(&mut self, cx: &mut Context<Self>) -> Div {
        let Some(app) = self
            .app_active
            .as_ref()
            .and_then(|id| self.apps.iter().find(|app| &app.id == id))
            .cloned()
            .or_else(|| self.inspect_target.clone())
        else {
            return div();
        };
        let command = app
            .uninstall_command(false)
            .unwrap_or_else(|| "No uninstaller registered".to_string());
        let active_id = self.app_active.clone();
        let confirm_force = self.confirm_force;
        let force_id = app.id.clone();
        let report = self
            .leftover
            .clone()
            .filter(|report| active_id.as_deref() == Some(report.app_id.as_str()));
        div()
            .flex_none()
            .rounded(px(theme::RADIUS_LG))
            .border_1()
            .border_color(rgba(theme::border()))
            .bg(rgb(theme::window()))
            .p_4()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.app_icon_tile(
                        &app,
                        28.,
                        theme::folder_periwinkle(),
                        theme::on_folder_periwinkle(),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(theme::FONT_TINY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::accent()))
                            .child(format!("INSPECTING · {}", app.name.to_uppercase())),
                    )
                    .child(
                        div()
                            .id("inspect-close")
                            .size(px(20.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|style| style.bg(rgba(theme::hover_strong())))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_leftover(cx);
                            }))
                            .child(icons::icon(icons::X, 11., theme::muted())),
                    ),
            )
            .child(
                div()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::muted()))
                    .child(format!(
                        "{} · {} · {}",
                        app.publisher
                            .clone()
                            .unwrap_or_else(|| "Unknown publisher".into()),
                        app.version.clone().unwrap_or_else(|| "no version".into()),
                        match app.scope {
                            InstallScope::Machine => "machine",
                            InstallScope::User => "current user",
                        }
                    )),
            )
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::faint()))
                    .truncate()
                    .child(format!(
                        "install: {}",
                        app.install_location
                            .clone()
                            .unwrap_or_else(|| "not declared".into())
                    )),
            )
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::faint()))
                    .truncate()
                    .child(format!("uninstall: {command}")),
            )
            .when(app_is_broken(&app), |column| {
                column.child(
                    div()
                        .rounded(px(theme::RADIUS_MD))
                        .bg(rgb(theme::folder_amber()))
                        .px_3()
                        .py_2()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::on_folder_amber()))
                        .child("Its uninstaller is missing or unreadable. Windows keeps listing it until the entry is removed - use Force remove."),
                )
            })
            .child(
                div()
                    .pt_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("force-remove")
                            .h(px(26.))
                            .px_3()
                            .rounded_full()
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .text_size(px(theme::FONT_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(if confirm_force {
                                0xffffff
                            } else {
                                theme::rose()
                            }))
                            .bg(rgb(if confirm_force {
                                theme::rose()
                            } else {
                                theme::folder_rose()
                            }))
                            .hover(|style| style.opacity(0.9))
                            .active(|style| style.opacity(0.8))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.force_remove_app(force_id.clone(), cx);
                            }))
                            .child(icons::icon(
                                icons::SHIELD_ALERT,
                                13.,
                                if confirm_force { 0xffffff } else { theme::rose() },
                            ))
                            .child(if confirm_force {
                                "Confirm force remove"
                            } else {
                                "Force remove"
                            }),
                    ),
            )
            .when(self.leftover_scanning, |card| {
                card.child(
                    div()
                        .pt_2()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_size(px(theme::FONT_UI))
                                .text_color(rgb(theme::muted()))
                                .child(
                                    div()
                                        .with_animation(
                                            "leftover-pulse",
                                            Animation::new(millis(800)).repeat(),
                                            |icon, delta| icon.opacity(0.4 + 0.6 * delta),
                                        )
                                        .child(icons::icon(icons::SEARCH, 15., theme::accent())),
                                )
                                .child("Scanning leftovers…"),
                        )
                        .children((0..3).map(|index| {
                            div()
                                .id(("leftover-skeleton", index as usize))
                                .h(px(22.))
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .size(px(12.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .bg(rgba(theme::track())),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .h(px(8.))
                                        .rounded_full()
                                        .bg(rgba(theme::track())),
                                )
                                .child(
                                    div()
                                        .w(px(36.))
                                        .h(px(8.))
                                        .rounded_full()
                                        .bg(rgba(theme::track())),
                                )
                        })),
                )
            })
            .when_some(report, |card, report| {
                let selected_count = report
                    .items
                    .iter()
                    .filter(|item| self.leftover_selected.contains(&item.path))
                    .count();
                let selected: u64 = report
                    .items
                    .iter()
                    .filter(|item| self.leftover_selected.contains(&item.path))
                    .map(|item| item.size)
                    .sum();
                let all_selected = selected_count == report.items.len();
                let registry_selected = report
                    .items
                    .iter()
                    .filter(|item| {
                        item.kind == LeftoverKind::Registry
                            && self.leftover_selected.contains(&item.path)
                    })
                    .count();
                let confirm_registry = self.confirm_registry;
        let deleting = self.leftover_deleting;
                card.child(
                    div()
                        .pt_2()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(theme::FONT_TINY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme::accent()))
                                        .child(format!(
                                            "LEFTOVERS · {} ITEMS",
                                            report.items.len()
                                        )),
                                )
                                .child(
                                    div()
                                        .font_features(ui::tnum())
                                        .text_size(px(theme::FONT_TINY))
                                        .text_color(rgb(theme::muted()))
                                        .child(format!(
                                            "{selected_count} selected · {}",
                                            format_bytes(selected)
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .id("leftover-list")
                                .max_h(px(150.))
                                .overflow_y_scroll().scrollbar_width(px(8.))
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .children(report.items.iter().take(40).enumerate().map(
                                    |(index, item)| {
                                        let checked = self.leftover_selected.contains(&item.path);
                                        let failed = self.leftover_failed.contains(&item.path);
                                        let toggle = item.path.clone();
                                        // Named per row so a locked item says what holds it.
                                        let holders = self
                                            .leftover_holder_by_path
                                            .get(&item.path)
                                            .cloned()
                                            .unwrap_or_default();
                                        div()
                                            .id(("leftover-row", index))
                                            .h(px(24.))
                                            .px_1()
                                            .rounded(px(theme::RADIUS_XS))
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .cursor_pointer()
                                            .hover(|style| style.bg(rgba(theme::hover())))
                                            .on_click(cx.listener(
                                                move |this, _: &ClickEvent, _, cx| {
                                                    if !this.leftover_selected.remove(&toggle) {
                                                        this.leftover_selected
                                                            .insert(toggle.clone());
                                                    }
                                                    cx.notify();
                                                },
                                            ))
                                            .child(
                                                div()
                                                    .size(px(14.))
                                                    .flex_none()
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .border_1()
                                                    .border_color(if checked {
                                                        rgb(theme::accent())
                                                    } else {
                                                        rgba(theme::border_strong())
                                                    })
                                                    .bg(if checked {
                                                        rgb(theme::accent())
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .when(checked, |check| {
                                                        check.child(icons::icon(
                                                            icons::CHECK,
                                                            9.,
                                                            theme::on_accent(),
                                                        ))
                                                    }),
                                            )
                                            .child(icons::icon(
                                                if item.kind == LeftoverKind::Registry {
                                                    icons::DATABASE
                                                } else {
                                                    icons::FOLDER
                                                },
                                                12.,
                                                theme::faint(),
                                            ))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::FONT_TINY))
                                                    .text_color(rgb(theme::muted()))
                                                    .child(item.path.clone()),
                                            )
                                            .when(item.kind == LeftoverKind::File, |row| {
                                                row.child(
                                                    div()
                                                        .font_features(ui::tnum())
                                                        .text_size(px(theme::FONT_TINY))
                                                        .text_color(rgb(theme::faint()))
                                                        .child(format_bytes(item.size)),
                                                )
                                            })
                                            .child(confidence_badge(item.confidence))
                                            .when(failed, |row| {
                                                row.child(
                                                    div()
                                                        .flex_none()
                                                        .rounded_full()
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .bg(rgb(theme::folder_rose()))
                                                        .text_size(px(theme::FONT_TINY))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(theme::on_folder_rose()))
                                                        .child("Failed"),
                                                )
                                            })
                                            .when(!holders.is_empty(), |row| {
                                                row.child(
                                                    div()
                                                        .flex_none()
                                                        .max_w(px(170.))
                                                        .truncate()
                                                        .text_size(px(theme::FONT_TINY))
                                                        .text_color(rgb(theme::rose()))
                                                        .child(format!(
                                                            "Held by {}",
                                                            holders.join(", ")
                                                        )),
                                                )
                                            })
                                    },
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    ui::pill_button(
                                        "leftover-toggle-all",
                                        if all_selected { "Select none" } else { "Select all" },
                                        icons::CHECK,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, _, cx| {
                                            if all_selected {
                                                this.leftover_selected.clear();
                                            } else {
                                                this.leftover_selected = this
                                                    .leftover
                                                    .as_ref()
                                                    .map(|report| {
                                                        report
                                                            .items
                                                            .iter()
                                                            .map(|item| item.path.clone())
                                                            .collect()
                                                    })
                                                    .unwrap_or_default();
                                            }
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(div().flex_1())
                                .when(!self.leftover_holders.is_empty(), |row| {
                                    row.child(
                                        div()
                                            .max_w(px(190.))
                                            .truncate()
                                            .text_size(px(theme::FONT_TINY))
                                            .text_color(rgb(theme::rose()))
                                            .child(format!(
                                                "Held by {}",
                                                self.leftover_holders.join(", ")
                                            )),
                                    )
                                })
                                .when(!self.leftover_failed.is_empty(), |row| {
                                    row.child(
                                        ui::pill_button(
                                            "leftover-retry-admin",
                                            if dfe_vfs::is_elevated() {
                                                "Retry failed"
                                            } else {
                                                "Retry as administrator"
                                            },
                                            icons::SHIELD_ALERT,
                                        )
                                        .on_click(cx.listener(
                                            |this, _: &ClickEvent, _, cx| {
                                                this.retry_failed_leftovers(cx)
                                            },
                                        )),
                                    )
                                })
                                .when(
                                    self.leftover.is_none() && !self.leftover_scanning,
                                    |row| {
                                        row.child(
                                            ui::pill_button(
                                                "leftover-scan",
                                                "Scan leftovers",
                                                icons::SEARCH,
                                            )
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _, cx| {
                                                    if let Some(target) =
                                                        this.inspect_target.clone()
                                                    {
                                                        this.scan_leftovers_for(target, cx);
                                                    }
                                                },
                                            )),
                                        )
                                    },
                                )
                                .child(
                                    ui::pill_button("leftover-skip", "Skip", icons::X)
                                        .on_click(cx.listener(
                                            |this, _: &ClickEvent, _, cx| {
                                                this.close_leftover(cx);
                                            },
                                        )),
                                )
                                .child(
                                    div()
                                        .id("leftover-delete")
                                        .h(px(28.))
                                        .px_3()
                                        .rounded_full()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_size(px(theme::FONT_UI))
                                        .font_weight(FontWeight::MEDIUM)
                                        .when(selected_count > 0 && !deleting, |button| {
                                            button
                                                .cursor_pointer()
                                                .text_color(rgb(if confirm_registry {
                                                    0xffffff
                                                } else {
                                                    theme::on_accent()
                                                }))
                                                .bg(rgb(if confirm_registry {
                                                    theme::rose()
                                                } else {
                                                    theme::accent()
                                                }))
                                                .hover(|style| style.opacity(0.9))
                                                .active(|style| style.opacity(0.8))
                                                .on_click(cx.listener(
                                                    |this, _: &ClickEvent, _, cx| {
                                                        this.delete_selected_leftovers(cx);
                                                    },
                                                ))
                                        })
                                        .when(selected_count == 0 || deleting, |button| {
                                            button
                                                .text_color(rgb(theme::faint()))
                                                .bg(rgba(theme::border_soft()))
                                        })
                                        .child(icons::icon(
                                            icons::TRASH_2,
                                            13.,
                                            if selected_count == 0 || deleting {
                                                theme::faint()
                                            } else if confirm_registry {
                                                0xffffff
                                            } else {
                                                theme::on_accent()
                                            },
                                        ))
                                        .child(if deleting {
                                            "Removing…".to_string()
                                        } else if confirm_registry && registry_selected > 0 {
                                            format!("Confirm delete ({selected_count})")
                                        } else {
                                            format!("Delete selected ({selected_count})")
                                        }),
                                ),
                        ),
                )
            })
    }

    pub(crate) fn uninstaller_view(&mut self, cx: &mut Context<Self>) -> Div {
        let apps = self.filtered_apps();
        let elevated = dfe_vfs::is_elevated();
        let shown = apps.len();
        let mut list = div()
            .id("apps-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scrollbar_width(px(8.))
            .flex()
            .flex_col()
            .gap_2()
            .pb_3();
        if apps.is_empty() {
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .py_8()
                    .text_size(px(theme::FONT_BODY))
                    .text_color(rgb(theme::faint()))
                    .child(icons::icon(icons::PACKAGE, 24., theme::faint()))
                    .child(if self.apps_scanning {
                        "Reading installed apps\u{2026}"
                    } else {
                        "No apps match this filter"
                    }),
            );
        }
        for (index, app) in apps.into_iter().enumerate() {
            let selected = self.app_selection.iter().any(|id| id == &app.id);
            let active = self.app_active.as_deref() == Some(app.id.as_str());
            list = list.child(self.app_row(&app, index, selected, active, cx));
        }

        let mut page = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_4()
            .px_6()
            .pt_5()
            .pb_4()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_family(theme::DISPLAY_FONT)
                                    .text_size(px(theme::FONT_DISPLAY))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(theme::text()))
                                    .truncate()
                                    .child("Deep Uninstaller"),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::FONT_BODY))
                                    .text_color(rgb(theme::muted()))
                                    .child(format!(
                                        "{} installed apps · {shown} shown · Leftover scanner with confidence scoring",
                                        self.apps.len()
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_none()
                            .child(
                                ui::pill_button(
                                    "apps-monitor",
                                    "Install with monitoring…",
                                    icons::DOWNLOAD,
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    if this.just_activated() {
                                        return;
                                    }
                                    this.open_install_monitor(cx);
                                })),
                            )
                            .when(!elevated, |row| {
                                row.child(
                                    div()
                                        .id("apps-admin")
                                        .h(px(28.))
                                        .px_3()
                                        .rounded_full()
                                        .border_1()
                                        .border_color(rgba((theme::accent() << 8) | 0x66))
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_size(px(theme::FONT_UI))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(theme::accent()))
                                        .cursor_pointer()
                                        .hover(|style| style.bg(rgb(theme::raised_hover())))
                                        .active(|style| style.opacity(0.8))
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            if this.just_activated() {
                                                return;
                                            }
                                            this.restart_elevated(cx)
                                        }))
                                        .child(icons::icon(icons::SHIELD_ALERT, 13., theme::accent()))
                                        .child("Run as administrator"),
                                )
                            })
                            .when(self.apps_tab == AppsTab::Startup, |row| {
                                row.child(
                                    ui::pill_button("startup-refresh", "Refresh", icons::ROTATE_CW)
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.reload_startup(cx);
                                        })),
                                )
                            })
                            .when(self.apps_tab != AppsTab::Startup, |row| {
                                row.child(self.app_search(cx))
                                    .child(self.batch_button(cx))
                                    .child(
                                        ui::icon_button("apps-refresh", icons::ROTATE_CW, false)
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _, cx| {
                                                    this.refresh_apps(cx);
                                                },
                                            )),
                                    )
                            }),
                    ),
            )
            .child(self.apps_tab_row(cx));
        if self.apps_tab == AppsTab::Startup {
            page = page.child(self.startup_list(cx));
        } else {
            page = page.child(self.app_chip_row(cx)).child(list);
        }
        if !self.quarantine_batches.is_empty() {
            page = page.child(self.quarantine_card(cx));
        }
        page
    }

    /// Removed items waiting for a Restore or a permanent Delete.
    fn quarantine_card(&mut self, cx: &mut Context<Self>) -> Div {
        let batches = self.quarantine_batches.clone();
        let mut card = div()
            .flex_none()
            .rounded(px(theme::RADIUS_XL))
            .bg(rgb(theme::window()))
            .p_3()
            .flex()
            .flex_col()
            .gap_1()
            .child(ui::section_label("QUARANTINE"));
        for (index, batch) in batches.iter().take(4).enumerate() {
            let restore_id = batch.id.clone();
            let delete_id = batch.id.clone();
            card = card.child(
                div()
                    .id(("quarantine-row", index))
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icons::icon(icons::DATABASE, 13., theme::slate()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::text_soft()))
                            .child(format!(
                                "{} item(s) \u{b7} {} \u{b7} {}",
                                batch.items,
                                format_bytes(batch.size),
                                batch.id
                            )),
                    )
                    .child(
                        ui::pill_button(("quarantine-restore", index), "Restore", icons::ROTATE_CW)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.notice =
                                    Some(match dfe_vfs::quarantine::restore_batch(&restore_id) {
                                        Ok(count) => format!("Restored {count} item(s)"),
                                        Err(error) => format!("Restore failed: {error}"),
                                    });
                                this.quarantine_batches = dfe_vfs::quarantine::list_batches();
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::pill_button(("quarantine-delete", index), "Delete", icons::TRASH_2)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.notice =
                                    Some(match dfe_vfs::quarantine::delete_batch(&delete_id) {
                                        Ok(()) => "Quarantine batch deleted".to_string(),
                                        Err(error) => format!("Could not delete batch: {error}"),
                                    });
                                this.quarantine_batches = dfe_vfs::quarantine::list_batches();
                                cx.notify();
                            })),
                    ),
            );
        }
        card
    }
}

fn tone_badge(label: &str, background: u32, foreground: u32) -> Div {
    div()
        .flex_none()
        .rounded_full()
        .px_1p5()
        .py_0p5()
        .bg(rgb(background))
        .text_size(px(theme::FONT_TINY))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(foreground))
        .child(label.to_string())
}

fn app_is_broken(app: &InstalledApp) -> bool {
    // An entry with no command, an unparseable one, or one whose executable is
    // gone is broken even if a registry entry exists.
    let command = app
        .quiet_uninstall_string
        .as_deref()
        .or(app.uninstall_string.as_deref());
    let Some(command) = command else {
        return true;
    };
    let Some((program, _)) = dfe_core::split_uninstall_command(command) else {
        return true;
    };
    let program = std::path::Path::new(program.trim_matches('"'));
    // A bare name ("msiexec") resolves through PATH; only an absolute path can
    // be checked here.
    if program.is_absolute() && !program.exists() {
        return true;
    }
    app.install_location
        .as_deref()
        .map(|location| !std::path::Path::new(location).exists())
        .unwrap_or(false)
}

/// Never hand a whole system root to the Recycle Bin.
fn removable_location(location: &str) -> bool {
    let path = std::path::Path::new(location);
    if !path.is_absolute() || location.trim().is_empty() {
        return false;
    }
    if dfe_vfs::is_drive_root(location) || path.components().count() < 3 {
        return false;
    }
    let lower = location.trim_end_matches(['\\', '/']).to_lowercase();
    let windows_dir = std::env::var("WINDIR")
        .unwrap_or_else(|_| "C:\\Windows".to_string())
        .to_lowercase();
    if lower.starts_with(&windows_dir) {
        return false;
    }
    for variable in [
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
        "LOCALAPPDATA",
        "APPDATA",
        "USERPROFILE",
    ] {
        if let Ok(root) = std::env::var(variable) {
            if lower == root.trim_end_matches(['\\', '/']).to_lowercase() {
                return false;
            }
        }
    }
    true
}

fn app_meta(app: &InstalledApp, measured: Option<u64>) -> String {
    let mut parts = Vec::new();
    if let Some(size) = measured.or(app.estimated_size) {
        parts.push(format_bytes(size));
    }
    if let Some(version) = &app.version {
        parts.push(format!("v{version}"));
    }
    if let Some(publisher) = &app.publisher {
        parts.push(publisher.clone());
    }
    parts.push(match app.scope {
        InstallScope::Machine => "Machine".to_string(),
        InstallScope::User => "User".to_string(),
    });
    parts.join(" · ")
}

fn app_tone(index: usize) -> (u32, u32) {
    let tones = [
        (theme::folder_periwinkle(), theme::on_folder_periwinkle()),
        (theme::folder_amber(), theme::on_folder_amber()),
        (theme::folder_rose(), theme::on_folder_rose()),
        (theme::folder_mint(), theme::on_folder_mint()),
    ];
    tones[index % tones.len()]
}

fn confidence_badge(confidence: u8) -> Div {
    let (background, foreground) = if confidence >= 90 {
        (theme::folder_mint(), theme::on_folder_mint())
    } else if confidence >= 70 {
        (theme::folder_amber(), theme::on_folder_amber())
    } else {
        (theme::folder_rose(), theme::on_folder_rose())
    };
    div()
        .flex_none()
        .rounded_full()
        .px_1p5()
        .py_0p5()
        .bg(rgb(background))
        .text_size(px(theme::FONT_TINY))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(foreground))
        .child(format!("{confidence}%"))
}
/// What a button in the uninstall dialog does, so the render code stays flat.
#[derive(Clone, Copy)]
enum WizardAction {
    Start,
    Cancel,
    Close,
    ForceRemove,
    Quarantine,
    Delete,
    DeleteBatch,
    Scan,
    CheckAgain,
    SelectAll,
}

/// Whether the app is still installed after its uninstaller returned.
fn app_still_installed(this: &ExplorerApp, app: &InstalledApp) -> bool {
    if app.id.starts_with("unregistered:") {
        app.install_location
            .as_deref()
            .map(|location| std::path::Path::new(location).exists())
            .unwrap_or(false)
    } else {
        this.apps.iter().any(|other| other.id == app.id)
    }
}

fn wizard_check(checked: bool) -> Div {
    div()
        .size(px(14.))
        .flex_none()
        .rounded(px(theme::RADIUS_XS))
        .border_1()
        .border_color(if checked {
            rgb(theme::accent())
        } else {
            rgba(theme::border_strong())
        })
        .bg(if checked {
            rgb(theme::accent())
        } else {
            rgba(0x00000000)
        })
        .flex()
        .items_center()
        .justify_center()
        .when(checked, |check| {
            check.child(icons::icon(icons::CHECK, 9., theme::on_accent()))
        })
}

fn mono_line(text: String) -> Div {
    div()
        .font_family(theme::MONO_FONT)
        .text_size(px(theme::FONT_TINY))
        .text_color(rgb(theme::faint()))
        .truncate()
        .child(text)
}

fn tier_colour(tier: LeftoverTier) -> u32 {
    match tier {
        LeftoverTier::Certain => theme::accent(),
        LeftoverTier::Likely => theme::muted(),
        LeftoverTier::Possible => theme::faint(),
    }
}
