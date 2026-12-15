//! The Deep Uninstaller page: inventory, leftover scanning and cleanup.

use dfe_core::{InstallScope, InstalledApp, LeftoverKind};
use dfe_vfs::scan_leftovers;
use gpui::{
    Animation, AnimationExt,
    ClickEvent, Context, Div, FontWeight, ParentElement, Stateful, StatefulInteractiveElement,
    Styled, div, millis, prelude::*, px, relative, rgb, rgba,
};

use crate::app::{AppChip, AppPage, AppsTab, ExplorerApp};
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
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme::SCRIM))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_leftover(cx);
            }))
            .child(
                div()
                    .id("leftover-modal-panel")
                    .w(px(760.))
                    .max_h(relative(0.86))
                    .overflow_y_scroll().scrollbar_width(px(8.))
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
        self.confirm_registry = false;
        cx.notify();
    }

    pub(crate) fn inspect_app(&mut self, id: String, cx: &mut Context<Self>) {
        self.leftover_failed.clear();
        self.leftover_holders.clear();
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
            let report = cx.background_spawn(async move { scan_leftovers(&app) }).await;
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
                        if removable_location(&location)
                            && std::path::Path::new(&location).exists()
                        {
                            items.push(QuarantineItem {
                                path: location,
                                kind: QuarantineKind::File,
                            });
                        }
                    }
                    let report = scan_leftovers(&app);
                    for item in report.items.iter().filter(|item| {
                        item.kind == LeftoverKind::Registry && item.confidence >= 70
                    }) {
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
            let (files_ok, _keys_ok, failed, holders) = cx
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
                    let (moved, failed) = match dfe_vfs::quarantine::quarantine(&items) {
                        Ok(batch) => (batch.items as u64, Vec::new()),
                        Err(error) => (0, vec![error]),
                    };
                    let holders = dfe_vfs::file_holders(&failed);
                    (moved, 0, failed, holders)
                })
                .await;
            this.update(cx, |this, cx| {
                this.leftover_deleting = false;
                this.notice = Some(if failed.is_empty() {
                    format!("Moved {files_ok} item(s) to Quarantine")
                } else {
                    format!(
                        "Moved {files_ok} item(s) to Quarantine · {} failed - close the app and retry",
                        failed.len()
                    )
                });
                this.quarantine_batches = dfe_vfs::quarantine::list_batches();
                if failed.is_empty() {
                    // Nothing left to review: get out of the way.
                    this.close_leftover(cx);
                } else {
                    this.leftover_failed = failed.iter().cloned().collect();
                    this.leftover_holders = holders;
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
                rgba(theme::BORDER_SOFT)
            })
            .bg(if selected {
                rgba(theme::ACCENT_WASH)
            } else {
                rgb(theme::WINDOW)
            })
            .p_4()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::RAISED_HOVER)))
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
                                rgb(theme::ACCENT)
                            } else {
                                rgba(theme::BORDER_STRONG)
                            })
                            .bg(if selected {
                                rgb(theme::ACCENT)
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
                                check.child(icons::icon(icons::CHECK, 12., theme::ON_ACCENT))
                            }),
                    )
                    .child(
                        div()
                            .size(px(44.))
                            .flex_none()
                            .rounded(px(theme::RADIUS_LG))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(tone))
                            .child(icons::icon(icons::PACKAGE, 22., ink)),
                    )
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
                                            .text_color(rgb(theme::TEXT))
                                            .child(name),
                                    )
                                    .when(broken, |row| {
                                        row.child(tone_badge(
                                            "Broken",
                                            theme::FOLDER_ROSE,
                                            theme::ON_FOLDER_ROSE,
                                        ))
                                    })
                                    .when(running, |row| {
                                        row.child(tone_badge(
                                            "Running",
                                            theme::FOLDER_AMBER,
                                            theme::ON_FOLDER_AMBER,
                                        ))
                                    })
                                    .when_some(protected, |row, reason| {
                                        row.child(tone_badge(
                                            reason,
                                            theme::FOLDER_PERIWINKLE,
                                            theme::ON_FOLDER_PERIWINKLE,
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(theme::FONT_META))
                                    .text_color(rgb(theme::MUTED))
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
                                    .text_color(rgb(theme::ACCENT))
                                    .bg(rgba(theme::ACCENT_WASH))
                                    .hover(|style| style.bg(rgba(theme::accent_alpha(0x24))))
                                    .active(|style| style.opacity(0.8))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.uninstall_ids(vec![uninstall_id.clone()], cx);
                                    }))
                            })
                            .when(!can_uninstall, |button| {
                                button
                                    .text_color(rgb(theme::FAINT))
                                    .bg(rgba(theme::BORDER_SOFT))
                            })
                            .child(icons::icon(
                                icons::TRASH_2,
                                13.,
                                if can_uninstall {
                                    theme::ACCENT
                                } else {
                                    theme::FAINT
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
                        .text_color(rgb(theme::ROSE))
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
                    .bg(rgb(theme::ACCENT))
                    .text_color(rgb(theme::ON_ACCENT))
            })
            .when(!active, |button| {
                button
                    .text_color(rgb(theme::MUTED))
                    .hover(|style| style.bg(rgba(theme::HOVER)))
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
            .overflow_y_scroll().scrollbar_width(px(8.))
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
                    .text_color(rgb(theme::FAINT))
                    .child(icons::icon(icons::TERMINAL, 24., theme::FAINT))
                    .child("No startup entries found"),
            );
        }
        for (index, entry) in self.startup.clone().into_iter().enumerate() {
            let (tone, ink) = app_tone(index);
            let removable = entry.clone();
            let toggle = entry.clone();
            let enabled = entry.enabled;
            list = list.child(
                div()
                    .id(("startup-row", index))
                    .rounded(px(theme::RADIUS_XL))
                    .bg(rgb(theme::WINDOW))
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
                                    .text_color(rgb(theme::TEXT))
                                    .child(entry.name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::FONT_TINY))
                                    .text_color(rgb(theme::MUTED))
                                    .child(entry.command.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .rounded_full()
                            .px_2()
                            .py_0p5()
                            .bg(rgba(theme::BORDER_SOFT))
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::FAINT))
                            .child(entry.source.clone()),
                    )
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
                            .text_color(rgb(if enabled { theme::EMERALD } else { theme::MUTED }))
                            .bg(rgba(theme::BORDER_SOFT))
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
                                if enabled { theme::EMERALD } else { theme::MUTED },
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
                            .text_color(rgb(theme::ROSE))
                            .bg(rgb(theme::FOLDER_ROSE))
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
                                        this.notice =
                                            Some(format!("Could not remove startup entry: {error}"));
                                    }
                                }
                                cx.notify();
                            }))
                            .child(icons::icon(icons::TRASH_2, 13., theme::ROSE))
                            .child("Remove"),
                    ),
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
                        pill.bg(rgb(theme::ACCENT))
                            .text_color(rgb(theme::ON_ACCENT))
                    })
                    .when(!active, |pill| {
                        pill.border_1()
                            .border_color(rgba(theme::BORDER))
                            .text_color(rgb(theme::MUTED))
                            .hover(|style| style.bg(rgba(theme::HOVER)))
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
                rgba(theme::BORDER)
            })
            .bg(if editing {
                rgba(theme::ACCENT_WASH)
            } else {
                rgb(theme::RAISED)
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
                    theme::ACCENT
                } else {
                    theme::MUTED
                },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(theme::FONT_BODY))
                    .text_color(if empty {
                        rgb(theme::FAINT)
                    } else {
                        rgb(theme::TEXT)
                    })
                    .child(text),
            )
            .when(editing, |input| {
                input.child(div().w(px(1.)).h(px(14.)).bg(rgb(theme::ACCENT)))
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
                        .hover(|style| style.bg(rgba(theme::HOVER_STRONG)))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.apps_filter.clear();
                            cx.notify();
                        }))
                        .child(icons::icon(icons::X, 12., theme::MUTED)),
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
                    .bg(rgb(theme::ACCENT))
                    .text_color(rgb(theme::ON_ACCENT))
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
                    .bg(rgba(theme::BORDER_SOFT))
                    .text_color(rgb(theme::FAINT))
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
            .border_color(rgba(theme::BORDER))
            .bg(rgb(theme::WINDOW))
            .p_4()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(theme::FONT_TINY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::ACCENT))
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
                            .hover(|style| style.bg(rgba(theme::HOVER_STRONG)))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_leftover(cx);
                            }))
                            .child(icons::icon(icons::X, 11., theme::MUTED)),
                    ),
            )
            .child(
                div()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::MUTED))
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
                    .text_color(rgb(theme::FAINT))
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
                    .text_color(rgb(theme::FAINT))
                    .truncate()
                    .child(format!("uninstall: {command}")),
            )
            .when(app_is_broken(&app), |column| {
                column.child(
                    div()
                        .rounded(px(theme::RADIUS_MD))
                        .bg(rgb(theme::FOLDER_AMBER))
                        .px_3()
                        .py_2()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::ON_FOLDER_AMBER))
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
                                theme::ROSE
                            }))
                            .bg(rgb(if confirm_force {
                                theme::ROSE
                            } else {
                                theme::FOLDER_ROSE
                            }))
                            .hover(|style| style.opacity(0.9))
                            .active(|style| style.opacity(0.8))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.force_remove_app(force_id.clone(), cx);
                            }))
                            .child(icons::icon(
                                icons::SHIELD_ALERT,
                                13.,
                                if confirm_force { 0xffffff } else { theme::ROSE },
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
                                .text_color(rgb(theme::MUTED))
                                .child(
                                    div()
                                        .with_animation(
                                            "leftover-pulse",
                                            Animation::new(millis(800)).repeat(),
                                            |icon, delta| icon.opacity(0.4 + 0.6 * delta),
                                        )
                                        .child(icons::icon(icons::SEARCH, 15., theme::ACCENT)),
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
                                        .bg(rgba(theme::TRACK)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .h(px(8.))
                                        .rounded_full()
                                        .bg(rgba(theme::TRACK)),
                                )
                                .child(
                                    div()
                                        .w(px(36.))
                                        .h(px(8.))
                                        .rounded_full()
                                        .bg(rgba(theme::TRACK)),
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
                                        .text_color(rgb(theme::ACCENT))
                                        .child(format!(
                                            "LEFTOVERS · {} ITEMS",
                                            report.items.len()
                                        )),
                                )
                                .child(
                                    div()
                                        .font_features(ui::tnum())
                                        .text_size(px(theme::FONT_TINY))
                                        .text_color(rgb(theme::MUTED))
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
                                        div()
                                            .id(("leftover-row", index))
                                            .h(px(24.))
                                            .px_1()
                                            .rounded(px(theme::RADIUS_XS))
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .cursor_pointer()
                                            .hover(|style| style.bg(rgba(theme::HOVER)))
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
                                                        rgb(theme::ACCENT)
                                                    } else {
                                                        rgba(theme::BORDER_STRONG)
                                                    })
                                                    .bg(if checked {
                                                        rgb(theme::ACCENT)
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
                                                            theme::ON_ACCENT,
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
                                                theme::FAINT,
                                            ))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::FONT_TINY))
                                                    .text_color(rgb(theme::MUTED))
                                                    .child(item.path.clone()),
                                            )
                                            .when(item.kind == LeftoverKind::File, |row| {
                                                row.child(
                                                    div()
                                                        .font_features(ui::tnum())
                                                        .text_size(px(theme::FONT_TINY))
                                                        .text_color(rgb(theme::FAINT))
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
                                                        .bg(rgb(theme::FOLDER_ROSE))
                                                        .text_size(px(theme::FONT_TINY))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(theme::ON_FOLDER_ROSE))
                                                        .child("Failed"),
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
                                            .text_color(rgb(theme::ROSE))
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
                                            "Retry as administrator",
                                            icons::SHIELD_ALERT,
                                        )
                                        .on_click(cx.listener(
                                            |this, _: &ClickEvent, _, cx| {
                                                this.restart_elevated(cx)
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
                                                    theme::ON_ACCENT
                                                }))
                                                .bg(rgb(if confirm_registry {
                                                    theme::ROSE
                                                } else {
                                                    theme::ACCENT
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
                                                .text_color(rgb(theme::FAINT))
                                                .bg(rgba(theme::BORDER_SOFT))
                                        })
                                        .child(icons::icon(
                                            icons::TRASH_2,
                                            13.,
                                            if selected_count == 0 || deleting {
                                                theme::FAINT
                                            } else if confirm_registry {
                                                0xffffff
                                            } else {
                                                theme::ON_ACCENT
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
        let shown = apps.len();
        let mut list = div()
            .id("apps-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll().scrollbar_width(px(8.))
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
                    .text_color(rgb(theme::FAINT))
                    .child(icons::icon(icons::PACKAGE, 24., theme::FAINT))
                    .child("No apps match this filter"),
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
                                    .text_color(rgb(theme::TEXT))
                                    .truncate()
                                    .child("Deep Uninstaller"),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::FONT_BODY))
                                    .text_color(rgb(theme::MUTED))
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
            .bg(rgb(theme::WINDOW))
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
                    .child(icons::icon(icons::DATABASE, 13., theme::SLATE))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::TEXT_SOFT))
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
                                this.notice = Some(match dfe_vfs::quarantine::restore_batch(&restore_id) {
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
                                this.notice = Some(match dfe_vfs::quarantine::delete_batch(&delete_id) {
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
    const TONES: [(u32, u32); 4] = [
        (theme::FOLDER_PERIWINKLE, theme::ON_FOLDER_PERIWINKLE),
        (theme::FOLDER_AMBER, theme::ON_FOLDER_AMBER),
        (theme::FOLDER_ROSE, theme::ON_FOLDER_ROSE),
        (theme::FOLDER_MINT, theme::ON_FOLDER_MINT),
    ];
    TONES[index % TONES.len()]
}

fn confidence_badge(confidence: u8) -> Div {
    let (background, foreground) = if confidence >= 90 {
        (theme::FOLDER_MINT, theme::ON_FOLDER_MINT)
    } else if confidence >= 70 {
        (theme::FOLDER_AMBER, theme::ON_FOLDER_AMBER)
    } else {
        (theme::FOLDER_ROSE, theme::ON_FOLDER_ROSE)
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