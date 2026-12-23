//! Storage page: drive overview, space categories, junk cleanup, large files
//! and duplicate detection.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use dfe_vfs::{DuplicateGroup, ScanResult};
use gpui::{
    ClickEvent, Context, Div, FontWeight, ParentElement, Stateful, StatefulInteractiveElement,
    Styled, div, prelude::*, px, relative, rgb, rgba,
};

use crate::app::{AppPage, ExplorerApp, same_path};
use crate::icons;
use crate::state::format_bytes;
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn open_storage(&mut self, cx: &mut Context<Self>) {
        self.set_page(AppPage::Storage, cx);
        self.start_health_scan(cx);
        // Only start the folder read where it is cheap: a drive root is
        // answered by the NTFS index, a random profile folder means walking
        // millions of files. Elsewhere the Scan button starts it on demand.
        if dfe_vfs::is_drive_root(&self.current_path()) {
            self.start_scan(cx);
        }
    }

    pub(crate) fn start_health_scan(&mut self, cx: &mut Context<Self>) {
        if !self.drive_health.is_empty() || self.health_scanning {
            return;
        }
        self.health_scanning = true;
        self.health_task = Some(cx.spawn(async move |this, cx| {
            let disks = cx
                .background_spawn(async move { dfe_vfs::drive_health() })
                .await;
            this.update(cx, |this, cx| {
                this.drive_health = disks;
                this.health_scanning = false;
                cx.notify();
            })
            .ok();
        }));
    }

    /// One UAC prompt for the reliability counters Windows hides from a
    /// normal process. The window stays where it is; the answer is read from
    /// the helper's output file.
    pub(crate) fn read_health_elevated(&mut self, cx: &mut Context<Self>) {
        if self.health_scanning {
            return;
        }
        self.health_scanning = true;
        self.health_task = Some(cx.spawn(async move |this, cx| {
            let disks = cx
                .background_spawn(async move { dfe_vfs::drive_health_elevated() })
                .await;
            this.update(cx, |this, cx| {
                this.health_scanning = false;
                match disks {
                    Some(disks) if !disks.is_empty() => {
                        let counters = disks
                            .iter()
                            .any(|disk| disk.reliability_available || disk.smart_available);
                        this.drive_health = disks;
                        this.notice = Some(if counters {
                            "Read drive reliability counters".to_string()
                        } else {
                            "The drives did not expose reliability counters".to_string()
                        });
                    }
                    _ => {
                        this.notice = Some(
                            "Administrator drive health read was cancelled or failed".to_string(),
                        );
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(crate) fn start_junk_scan(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.junk_scan_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.junk_scan_cancel = Some(cancel.clone());
        self.junk_scanning = true;
        self.junk_task = Some(cx.spawn(async move |this, cx| {
            let scan_cancel = cancel.clone();
            let task_cancel = cancel.clone();
            let (scanned, recycle, browsers, exclusions) = cx
                .background_spawn(async move {
                    let scanned = dfe_vfs::clean::scan_available(&scan_cancel);
                    (
                        scanned,
                        dfe_vfs::recycle_bin_size(),
                        dfe_vfs::running_apps(),
                        dfe_vfs::clean::user_exclusions().len(),
                    )
                })
                .await;
            this.update(cx, |this, cx| {
                // A newer scan owns the page now; drop this one's answer.
                let current = this
                    .junk_scan_cancel
                    .as_ref()
                    .map(|active| Arc::ptr_eq(active, &task_cancel))
                    .unwrap_or(false);
                if !current {
                    return;
                }
                this.clean_rules = scanned;
                this.junk_stats = this
                    .clean_rules
                    .iter()
                    .filter(|entry| entry.scan.applicable || entry.scan.size > 0)
                    .map(|entry| {
                        (
                            entry.rule.name.clone(),
                            entry.rule.id.clone(),
                            entry.scan.size,
                        )
                    })
                    .collect();
                this.recycle_size = recycle;
                this.open_apps = browsers.into_iter().map(str::to_string).collect();
                this.clean_exclusions = exclusions;
                if this.junk_selected.is_empty() {
                    let mut recommended: std::collections::HashSet<String> = this
                        .clean_rules
                        .iter()
                        .filter(|entry| entry.scan.applicable && entry.rule.safe)
                        .map(|entry| entry.rule.id.clone())
                        .collect();
                    recommended.insert(crate::app::RECYCLE_BIN.to_string());
                    this.junk_selected = recommended;
                } else {
                    let known: std::collections::HashSet<String> = this
                        .clean_rules
                        .iter()
                        .map(|entry| entry.rule.id.clone())
                        .collect();
                    this.junk_selected
                        .retain(|id| id == crate::app::RECYCLE_BIN || known.contains(id));
                }
                this.junk_scanning = false;
                this.junk_scan_cancel = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(crate) fn cancel_junk_scan(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.junk_scan_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        self.notice = Some("Stopping the scan after the current rule".to_string());
        cx.notify();
    }

    pub(crate) fn cancel_junk_clean(&mut self, cx: &mut Context<Self>) {
        if let Some(status) = &self.junk_progress {
            status.cancel();
        }
        cx.notify();
    }

    pub(crate) fn clean_selected_junk(&mut self, cx: &mut Context<Self>) {
        let empty_bin = self.junk_selected.contains(crate::app::RECYCLE_BIN);
        let elevated = dfe_vfs::is_elevated();
        let mut normal: Vec<dfe_vfs::clean::Rule> = Vec::new();
        let mut admin: Vec<dfe_vfs::clean::Rule> = Vec::new();
        let mut total = if empty_bin { self.recycle_size } else { 0 };
        for entry in &self.clean_rules {
            if !self.junk_selected.contains(&entry.rule.id) {
                continue;
            }
            total = total.saturating_add(entry.scan.size);
            if !elevated && entry.scan.needs_admin {
                admin.push(entry.rule.clone());
            } else {
                normal.push(entry.rule.clone());
            }
        }
        if normal.is_empty() && admin.is_empty() && !empty_bin {
            return;
        }
        self.junk_selected.clear();
        self.run_clean_job(normal, admin, total, empty_bin, cx);
    }

    pub(crate) fn run_clean_job(
        &mut self,
        normal: Vec<dfe_vfs::clean::Rule>,
        admin: Vec<dfe_vfs::clean::Rule>,
        total: u64,
        empty_bin: bool,
        cx: &mut Context<Self>,
    ) {
        let status = dfe_vfs::clean::JobStatus::new(total);
        self.junk_progress = Some(status.clone());
        let task_status = status.clone();
        self.junk_task = Some(cx.spawn(async move |this, cx| {
            let (outcome, admin_skipped) = cx
                .background_spawn(async move {
                    let mut outcome = dfe_vfs::clean::CleanOutcome::default();
                    if !normal.is_empty() {
                        outcome.merge(dfe_vfs::clean::execute_rules(&normal, &status));
                    }
                    if empty_bin {
                        let before = dfe_vfs::recycle_bin_size();
                        if dfe_vfs::empty_recycle_bin() {
                            status.progress.freed.fetch_add(before, Ordering::Relaxed);
                            status
                                .progress
                                .processed
                                .fetch_add(before.max(1), Ordering::Relaxed);
                            outcome.freed = outcome.freed.saturating_add(before);
                        }
                    }
                    let mut admin_skipped = !admin.is_empty();
                    if !admin.is_empty() && !status.is_cancelled() {
                        let stamp = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|elapsed| elapsed.as_nanos())
                            .unwrap_or(0);
                        let base = std::env::temp_dir()
                            .join(format!("dfe-clean-{}-{stamp}", std::process::id()));
                        let job_path = base.with_extension("job.json");
                        let out_path = base.with_extension("out.json");
                        let exclusions = dfe_vfs::clean::user_exclusions();
                        let written =
                            dfe_vfs::clean::write_worker_job(&job_path, &admin, &exclusions)
                                .is_ok();
                        let launched = written
                            && std::env::current_exe().ok().is_some_and(|exe| {
                                dfe_vfs::run_elevated(
                                    &exe.to_string_lossy(),
                                    &[
                                        "--clean-worker".to_string(),
                                        job_path.to_string_lossy().to_string(),
                                        out_path.to_string_lossy().to_string(),
                                    ],
                                )
                            });
                        if launched {
                            if let Ok(elevated_outcome) =
                                dfe_vfs::clean::read_worker_outcome(&out_path)
                            {
                                status
                                    .progress
                                    .freed
                                    .fetch_add(elevated_outcome.freed, Ordering::Relaxed);
                                status
                                    .progress
                                    .processed
                                    .fetch_add(elevated_outcome.freed.max(1), Ordering::Relaxed);
                                status
                                    .progress
                                    .removed
                                    .fetch_add(elevated_outcome.removed, Ordering::Relaxed);
                                status
                                    .progress
                                    .failed
                                    .fetch_add(elevated_outcome.failed, Ordering::Relaxed);
                                outcome.merge(elevated_outcome);
                                admin_skipped = false;
                            }
                        }
                        let _ = std::fs::remove_file(&job_path);
                        let _ = std::fs::remove_file(&out_path);
                    }
                    status.progress.finished.store(true, Ordering::Relaxed);
                    (outcome, admin_skipped)
                })
                .await;
            this.update(cx, |this, cx| {
                this.junk_progress = None;
                let mut message = format!(
                    "Freed {} · {} items · {} skipped",
                    format_bytes(outcome.freed),
                    outcome.removed,
                    outcome.failed
                );
                if admin_skipped {
                    message.push_str(" · administrator rules skipped (elevation declined)");
                }
                if task_status.is_cancelled() {
                    message.push_str(" · cancelled after the current rule");
                }
                this.notice = Some(message);
                this.scan_cache.clear();
                this.start_junk_scan(cx);
                cx.notify();
            })
            .ok();
        }));
        self.junk_ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let keep = this
                    .update(cx, |this, cx| {
                        cx.notify();
                        let running = this.junk_progress.is_some();
                        if !running {
                            this.junk_ticker = None;
                        }
                        running
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
        cx.notify();
    }

    pub(crate) fn wipe_free_space(&mut self, cx: &mut Context<Self>) {
        let root = std::env::var("SystemDrive")
            .map(|drive| format!("{drive}\\"))
            .unwrap_or_else(|_| "C:\\".to_string());
        self.notice = Some("Wiping free space on the system drive…".to_string());
        cx.notify();
        self.wipe_task = Some(cx.spawn(async move |this, cx| {
            let written = cx
                .background_spawn(async move {
                    let stamp = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|elapsed| elapsed.as_nanos())
                        .unwrap_or(0);
                    let out = std::env::temp_dir()
                        .join(format!("dfe-wipe-{}-{stamp}.txt", std::process::id()));
                    let exe = std::env::current_exe().ok()?;
                    let ok = dfe_vfs::run_elevated(
                        &exe.to_string_lossy(),
                        &[
                            "--clean-wipe".to_string(),
                            root,
                            out.to_string_lossy().to_string(),
                        ],
                    );
                    let written = if ok {
                        std::fs::read_to_string(&out)
                            .ok()
                            .and_then(|text| text.trim().parse::<u64>().ok())
                    } else {
                        None
                    };
                    let _ = std::fs::remove_file(&out);
                    written
                })
                .await;
            this.update(cx, |this, cx| {
                this.wipe_task = None;
                this.notice = Some(match written {
                    Some(bytes) => format!("Wiped free space · {} written", format_bytes(bytes)),
                    None => "Free space wipe was cancelled or could not run".to_string(),
                });
                cx.notify();
            })
            .ok();
        }));
    }

    fn delete_duplicate_copies(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let count = paths.len();
        self.duplicate_task = Some(cx.spawn(async move |this, cx| {
            let deleted = cx
                .background_spawn(async move {
                    let mut deleted = 0usize;
                    for path in paths {
                        if trash::delete(&path).is_ok() {
                            deleted += 1;
                        }
                    }
                    deleted
                })
                .await;
            this.update(cx, |this, cx| {
                this.notice = Some(format!(
                    "Moved {deleted} of {count} duplicate(s) to the Recycle Bin"
                ));
                this.duplicates = None;
                this.scan_cache.clear();
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn start_duplicate_scan(&mut self, cx: &mut Context<Self>) {
        let path = self.current_path();
        let Some(scan) = self
            .scan
            .clone()
            .filter(|scan| same_path(&scan.root.path, &path))
        else {
            return;
        };
        self.duplicates_scanning = true;
        self.duplicate_task = Some(cx.spawn(async move |this, cx| {
            let groups = cx
                .background_spawn(async move { dfe_vfs::find_duplicates(&scan.root) })
                .await;
            this.update(cx, |this, cx| {
                this.duplicates = Some(groups);
                this.duplicates_scanning = false;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(crate) fn storage_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let path = self.current_path();
        let scan = self
            .scan
            .clone()
            .filter(|scan| same_path(&scan.root.path, &path));
        let mut page = div()
            .id("storage-page")
            .size_full()
            .overflow_y_scroll()
            .scrollbar_width(px(8.))
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            .child(self.storage_header(&path, cx))
            .child(self.drive_cards(cx))
            .child(self.drive_health_card(cx));

        page = if self.scan_running {
            page.child(scanning_note(&path))
        } else if let Some(scan) = scan.as_ref() {
            page.child(self.category_card(scan))
        } else {
            page.child(empty_note(cx))
        };

        page = page.child(self.storage_suggestions(cx));
        page = page.child(
            div().flex().gap_3().items_start().child(
                div()
                    .w(px(320.))
                    .flex_none()
                    .child(self.duplicates_card(cx)),
            ),
        );

        if let Some(scan) = scan.as_ref() {
            page = page.child(
                div()
                    .flex()
                    .gap_3()
                    .items_start()
                    .child(div().flex_1().min_w_0().child(large_files_card(scan, cx)))
                    .child(
                        div()
                            .w(px(320.))
                            .flex_none()
                            .child(self.empty_folders_card(scan, cx)),
                    ),
            );
            page = page.child(old_files_card(scan, cx));
        }
        page
    }

    fn empty_folders_card(&mut self, scan: &ScanResult, cx: &mut Context<Self>) -> Div {
        let folders = dfe_vfs::find_empty_folders(&scan.root);
        let count = folders.len();
        let to_remove = folders.clone();
        let mut card = div()
            .rounded(px(theme::RADIUS_LG))
            .bg(rgb(theme::panel()))
            .p_3()
            .flex()
            .flex_col()
            .gap_1()
            .child(ui::section_label("EMPTY FOLDERS"));
        if count == 0 {
            card = card.child(
                div()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::faint()))
                    .child("No empty folders."),
            );
        } else {
            card = card
                .child(
                    div()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::faint()))
                        .child(format!("{count} folders hold nothing")),
                )
                .children(folders.iter().take(8).map(|folder| {
                    div()
                        .truncate()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::muted()))
                        .child(folder.clone())
                }))
                .child(div().pt_1().child(
                    ui::pill_button("empty-remove", "Remove", icons::TRASH_2).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.remove_empty_folders_now(to_remove.clone(), cx);
                        }),
                    ),
                ));
        }
        card
    }

    fn remove_empty_folders_now(&mut self, folders: Vec<String>, cx: &mut Context<Self>) {
        if folders.is_empty() {
            return;
        }
        let count = folders.len();
        self.junk_task = Some(cx.spawn(async move |this, cx| {
            let removed = cx
                .background_spawn(async move { dfe_vfs::remove_empty_folders(&folders) })
                .await;
            this.update(cx, |this, cx| {
                this.notice = Some(format!("Removed {removed} of {count} empty folder(s)"));
                this.scan_cache.clear();
                this.rescan(cx);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn storage_header(&mut self, path: &str, cx: &mut Context<Self>) -> Div {
        div()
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
                    .child(
                        div()
                            .font_family(theme::DISPLAY_FONT)
                            .text_size(px(theme::FONT_DISPLAY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::text()))
                            .child("Storage"),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(theme::FONT_META))
                            .text_color(rgb(theme::muted()))
                            .child(format!("Clean up and reclaim space \u{b7} {path}")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.drive_selector(cx))
                    .child(
                        ui::pill_button("storage-rescan", "Rescan", icons::ROTATE_CW)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.rescan(cx))),
                    ),
            )
    }

    pub(crate) fn drive_cards(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_wrap()
            .gap_3()
            .children(
                self.drives
                    .clone()
                    .into_iter()
                    .enumerate()
                    .map(|(index, drive)| {
                        let mount = drive.mount_point.clone();
                        let used = drive.total_bytes.saturating_sub(drive.free_bytes);
                        let percent = if drive.total_bytes > 0 {
                            used as f32 / drive.total_bytes as f32
                        } else {
                            0.
                        };
                        let bar_color = if percent > 0.9 {
                            theme::rose()
                        } else if percent > 0.7 {
                            theme::amber()
                        } else {
                            theme::accent()
                        };
                        let label = drive.label.clone().unwrap_or_else(|| drive.name.clone());
                        div()
                            .id(("storage-drive", index))
                            .w(px(250.))
                            .rounded(px(theme::RADIUS_LG))
                            .bg(rgb(theme::panel()))
                            .p_3()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .cursor_pointer()
                            .hover(|style| style.bg(rgba(theme::hover())))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.navigate(mount.clone(), cx);
                                this.set_page(AppPage::Explorer, cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(theme::FONT_UI))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(theme::text()))
                                            .child(label),
                                    )
                                    .child(
                                        div()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::FONT_TINY))
                                            .text_color(rgb(theme::faint()))
                                            .child(format!("{:.0}%", percent * 100.)),
                                    ),
                            )
                            .child(
                                div()
                                    .h(px(6.))
                                    .w_full()
                                    .rounded_full()
                                    .bg(rgba(theme::track()))
                                    .child(
                                        div()
                                            .h_full()
                                            .rounded_full()
                                            .bg(rgb(bar_color))
                                            .w(relative(percent)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::FONT_TINY))
                                    .text_color(rgb(theme::faint()))
                                    .child(format!(
                                        "{} free of {}",
                                        format_bytes(drive.free_bytes),
                                        format_bytes(drive.total_bytes)
                                    )),
                            )
                    }),
            )
    }

    pub(crate) fn drive_health_card(&mut self, cx: &mut Context<Self>) -> Div {
        let disks = self.drive_health.clone();
        let elevated = dfe_vfs::is_elevated();
        let needs_admin = !elevated
            && disks
                .iter()
                .any(|disk| !disk.reliability_available && !disk.smart_available);
        let mut header = div()
            .flex()
            .items_center()
            .gap_2()
            .child(ui::section_label("DRIVE HEALTH"))
            .child(div().flex_1());
        if needs_admin {
            header = header.child(
                ui::pill_button(
                    "health-elevate",
                    if self.health_scanning {
                        "Reading\u{2026}"
                    } else {
                        "Read as administrator"
                    },
                    icons::SHIELD_ALERT,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if this.just_activated() {
                        return;
                    }
                    this.read_health_elevated(cx);
                })),
            );
        }
        let mut card = div()
            .rounded(px(theme::RADIUS_LG))
            .bg(rgb(theme::panel()))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(header);
        if disks.is_empty() {
            card = card.child(
                div()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::faint()))
                    .child(if self.health_scanning {
                        "Reading drive health\u{2026}"
                    } else {
                        "No drive health data."
                    }),
            );
        }
        for (index, disk) in disks.into_iter().enumerate() {
            let healthy = disk.health.eq_ignore_ascii_case("healthy");
            let mut counters = div().flex().items_center().gap_1();
            if let Some(wear) = disk.wear {
                counters = counters.child(health_badge(
                    format!("{wear}% wear"),
                    theme::folder_amber(),
                    theme::on_folder_amber(),
                ));
            }
            if let Some(temperature) = disk.temperature {
                counters = counters.child(health_badge(
                    format!("{temperature}\u{b0}C"),
                    theme::folder_periwinkle(),
                    theme::on_folder_periwinkle(),
                ));
            }
            if let Some(hours) = disk.power_on_hours {
                counters = counters.child(health_badge(
                    format!("{hours} h"),
                    theme::folder_mint(),
                    theme::on_folder_mint(),
                ));
            }
            let mut meta = format!(
                "{} \u{b7} {} \u{b7} {}",
                if disk.media_type.is_empty() {
                    "Disk"
                } else {
                    disk.media_type.as_str()
                },
                if disk.bus_type.is_empty() {
                    "?"
                } else {
                    disk.bus_type.as_str()
                },
                format_bytes(disk.size_bytes),
            );
            if let Some(spare) = disk.available_spare {
                meta.push_str(&format!(" \u{b7} {spare}% spare"));
            }
            if let Some(cycles) = disk.power_cycles {
                meta.push_str(&format!(" \u{b7} {cycles} power cycles"));
            }
            let mut row = div()
                .id(("health-row", index))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(icons::icon(icons::HARD_DRIVE, 15., theme::slate()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::FONT_UI))
                                        .text_color(rgb(theme::text_soft()))
                                        .child(disk.model.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::FONT_TINY))
                                        .text_color(rgb(theme::faint()))
                                        .child(meta),
                                ),
                        )
                        .child(counters)
                        .when(disk.smart_available || disk.reliability_available, |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .text_size(px(theme::FONT_TINY))
                                    .text_color(rgb(theme::faint()))
                                    .child(if disk.smart_available {
                                        "SMART"
                                    } else {
                                        "Windows"
                                    }),
                            )
                        })
                        .when(disk.critical_warning, |row| {
                            row.child(health_badge(
                                "Warning".to_string(),
                                theme::folder_rose(),
                                theme::on_folder_rose(),
                            ))
                        })
                        .child(health_badge(
                            if disk.health.is_empty() {
                                "Unknown".to_string()
                            } else {
                                disk.health.clone()
                            },
                            if healthy {
                                theme::folder_mint()
                            } else {
                                theme::folder_rose()
                            },
                            if healthy {
                                theme::on_folder_mint()
                            } else {
                                theme::on_folder_rose()
                            },
                        )),
                );
            if let Some(life) = disk.life_remaining {
                let life_color = if life < 10 {
                    theme::rose()
                } else if life < 30 {
                    theme::amber()
                } else {
                    theme::emerald()
                };
                row = row.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .h(px(6.))
                                .rounded_full()
                                .overflow_hidden()
                                .bg(rgba(theme::track()))
                                .child(
                                    div()
                                        .h_full()
                                        .rounded_full()
                                        .bg(rgb(life_color))
                                        .w(relative(life as f32 / 100.)),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .font_features(ui::tnum())
                                .text_size(px(theme::FONT_TINY))
                                .text_color(rgb(theme::muted()))
                                .child(format!("{life}% life remaining")),
                        ),
                );
            } else if disk.wear.is_none() {
                row = row.child(
                    div()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::faint()))
                        .child(if elevated {
                            "This drive does not report wear".to_string()
                        } else {
                            "Wear and power-on hours need administrator rights on this drive"
                                .to_string()
                        }),
                );
            }
            card = card.child(row);
        }
        card
    }

    fn category_card(&mut self, scan: &ScanResult) -> Div {
        let categories = categorize(scan);
        let total = scan.total.max(1) as f32;
        let mut card = div()
            .rounded(px(theme::RADIUS_LG))
            .bg(rgb(theme::panel()))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(ui::section_label("SPACE BREAKDOWN"))
                    .child(
                        div()
                            .font_features(ui::tnum())
                            .text_size(px(theme::FONT_META))
                            .text_color(rgb(theme::muted()))
                            .child(format_bytes(scan.total)),
                    ),
            )
            .child(
                div()
                    .h(px(10.))
                    .w_full()
                    .rounded_full()
                    .overflow_hidden()
                    .bg(rgba(theme::track()))
                    .flex()
                    .children(categories.iter().map(|(_, size, color)| {
                        div()
                            .h_full()
                            .bg(rgb(*color))
                            .w(relative(*size as f32 / total))
                    })),
            );
        for (label, size, color) in categories {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().size(px(8.)).rounded_full().bg(rgb(color)))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::text_soft()))
                            .child(label),
                    )
                    .child(
                        div()
                            .font_features(ui::tnum())
                            .text_size(px(theme::FONT_META))
                            .text_color(rgb(theme::muted()))
                            .child(format!(
                                "{} \u{b7} {:.0}%",
                                format_bytes(size),
                                size as f32 / total * 100.
                            )),
                    ),
            );
        }
        card
    }

    fn storage_suggestions(&mut self, cx: &mut Context<Self>) -> Div {
        let largest = self
            .scan
            .as_ref()
            .and_then(|scan| scan.largest_files.first().cloned());
        let largest_detail = match &largest {
            Some(file) => format!("{} \u{b7} {}", file.name, format_bytes(file.size)),
            None => "Scan a folder to find the biggest files".to_string(),
        };
        let largest_parent = largest.as_ref().map(|file| {
            std::path::Path::new(&file.path)
                .parent()
                .map(|parent| parent.to_string_lossy().to_string())
                .unwrap_or_else(|| file.path.clone())
        });
        let downloads = self
            .locations
            .iter()
            .find(|location| location.id == "downloads")
            .map(|location| location.path.clone());
        let downloads_detail = downloads
            .clone()
            .unwrap_or_else(|| "No Downloads folder".to_string());
        let duplicates_detail = match &self.duplicates {
            Some(groups) if !groups.is_empty() => {
                format!("{} groups found \u{b7} ready to clean", groups.len())
            }
            Some(_) => "No duplicates found".to_string(),
            None => "Not scanned yet".to_string(),
        };
        div()
            .flex()
            .flex_wrap()
            .gap_3()
            .child(suggestion_card(
                "Clean large files",
                largest_detail,
                "Open",
                icons::FILE_TEXT,
                theme::accent(),
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(parent) = largest_parent.clone() {
                        this.navigate(parent, cx);
                        this.set_page(AppPage::Explorer, cx);
                    }
                }),
            ))
            .child(suggestion_card(
                "Manage downloaded files",
                downloads_detail,
                "Open",
                icons::DOWNLOAD,
                theme::amber(),
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(path) = downloads.clone() {
                        this.navigate(path, cx);
                        this.set_page(AppPage::Explorer, cx);
                    }
                }),
            ))
            .child(suggestion_card(
                "Delete duplicate files",
                duplicates_detail,
                "Find",
                icons::COPY,
                theme::violet(),
                cx.listener(|this, _: &ClickEvent, _, cx| this.start_duplicate_scan(cx)),
            ))
    }

    fn duplicates_card(&mut self, cx: &mut Context<Self>) -> Div {
        let duplicates = self.duplicates.clone();
        let mut card =
            div()
                .rounded(px(theme::RADIUS_LG))
                .bg(rgb(theme::panel()))
                .p_3()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(ui::section_label("DUPLICATES"))
                        .child(div().flex_1())
                        .child(
                            ui::pill_button(
                                "dupes-scan",
                                if self.duplicates_scanning {
                                    "Hashing\u{2026}"
                                } else {
                                    "Find"
                                },
                                icons::SEARCH,
                            )
                            .on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| this.start_duplicate_scan(cx),
                            )),
                        ),
                );
        let note = |text: &str| {
            div()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::faint()))
                .child(text.to_string())
        };
        match duplicates {
            None => card = card.child(note("Finds identical files in the scanned folder.")),
            Some(groups) if groups.is_empty() => {
                card = card.child(note("No duplicates found."));
            }
            Some(groups) => {
                let wasted: u64 = groups
                    .iter()
                    .map(|group| group.size.saturating_mul(group.paths.len() as u64 - 1))
                    .sum();
                card = card.child(
                    div()
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::muted()))
                        .child(format!(
                            "{} groups \u{b7} {} wasted",
                            groups.len(),
                            format_bytes(wasted)
                        )),
                );
                for (index, group) in groups.iter().take(12).enumerate() {
                    card = card.child(duplicate_row(index, group, cx));
                }
                if groups.len() > 12 {
                    card = card.child(note(&format!("and {} more groups", groups.len() - 12)));
                }
            }
        }
        card
    }
}

fn duplicate_row(
    index: usize,
    group: &DuplicateGroup,
    cx: &mut Context<ExplorerApp>,
) -> Stateful<Div> {
    let copies = group.paths[1..].to_vec();
    let copy_count = copies.len();
    div()
        .id(("dupe-group", index))
        .py_1()
        .flex()
        .flex_col()
        .gap_0p5()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .font_features(ui::tnum())
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::text_soft()))
                        .child(format_bytes(group.size)),
                )
                .child(
                    div()
                        .px_1()
                        .rounded(px(theme::RADIUS_XS))
                        .bg(rgba(theme::accent_wash()))
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::accent_soft()))
                        .child(format!("\u{d7} {}", group.paths.len())),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .id(("dupe-delete", index))
                        .px_2()
                        .h(px(24.))
                        .rounded(px(theme::RADIUS_XS))
                        .flex()
                        .items_center()
                        .gap_1()
                        .cursor_pointer()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::rose()))
                        .hover(|style| style.bg(rgba(theme::hover())))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.delete_duplicate_copies(copies.clone(), cx);
                        }))
                        .child(icons::icon(icons::TRASH_2, 11., theme::rose()))
                        .child(format!("delete {copy_count} copy")),
                ),
        )
        .child(
            div()
                .truncate()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::faint()))
                .child(group.paths[0].clone()),
        )
}

fn suggestion_card(
    title: &'static str,
    detail: String,
    action: &'static str,
    icon: &'static [u8],
    color: u32,
    on_click: impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Div {
    div()
        .flex_1()
        .min_w(px(240.))
        .rounded(px(theme::RADIUS_LG))
        .bg(rgb(theme::panel()))
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .size(px(30.))
                .rounded(px(theme::RADIUS_SM))
                .bg(rgba(theme::accent_wash()))
                .flex()
                .items_center()
                .justify_center()
                .child(icons::icon(icon, 15., color)),
        )
        .child(
            div()
                .text_size(px(theme::FONT_TITLE))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::text()))
                .child(title),
        )
        .child(
            div()
                .flex_1()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::faint()))
                .child(detail),
        )
        .child(ui::pill_button(title, action, icons::CHEVRON_RIGHT).on_click(on_click))
}

fn large_files_card(scan: &ScanResult, cx: &mut Context<ExplorerApp>) -> Div {
    let max = scan
        .largest_files
        .first()
        .map(|file| file.size)
        .unwrap_or(1)
        .max(1);
    let mut card = div()
        .rounded(px(theme::RADIUS_LG))
        .bg(rgb(theme::panel()))
        .p_3()
        .flex()
        .flex_col()
        .gap_1()
        .child(ui::section_label("LARGE FILES"));
    if scan.largest_files.is_empty() {
        card = card.child(
            div()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::faint()))
                .child("No files scanned."),
        );
    }
    for (index, file) in scan.largest_files.iter().take(10).enumerate() {
        let path = file.path.clone();
        card = card.child(
            div()
                .id(("storage-large", index))
                .h(px(32.))
                .px_2()
                .rounded(px(theme::RADIUS_SM))
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .hover(|style| style.bg(rgba(theme::hover())))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let parent = std::path::Path::new(&path)
                        .parent()
                        .map(|parent| parent.to_string_lossy().to_string())
                        .unwrap_or_else(|| path.clone());
                    this.navigate(parent, cx);
                    this.pane_mut().selection = vec![path.clone()];
                    this.pane_mut().anchor = None;
                    this.set_page(AppPage::Explorer, cx);
                }))
                .child(icons::icon(icons::FILE, 13., theme::slate()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::text_soft()))
                        .child(file.path.clone()),
                )
                .child(
                    div()
                        .w(px(120.))
                        .h(px(4.))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(rgba(theme::track()))
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(rgb(theme::accent()))
                                .w(relative(file.size as f32 / max as f32)),
                        ),
                )
                .child(
                    div()
                        .w(px(80.))
                        .text_right()
                        .font_features(ui::tnum())
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::muted()))
                        .child(format_bytes(file.size)),
                ),
        );
    }
    card
}

fn old_files_card(scan: &ScanResult, cx: &mut Context<ExplorerApp>) -> Div {
    let mut card = div()
        .rounded(px(theme::RADIUS_LG))
        .bg(rgb(theme::panel()))
        .p_3()
        .flex()
        .flex_col()
        .gap_1()
        .child(ui::section_label("OLD FILES"));
    if scan.oldest_files.is_empty() {
        card = card.child(
            div()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::faint()))
                .child("No files scanned."),
        );
    }
    for (index, file) in scan.oldest_files.iter().take(10).enumerate() {
        let path = file.path.clone();
        card = card.child(
            div()
                .id(("storage-old", index))
                .h(px(32.))
                .px_2()
                .rounded(px(theme::RADIUS_SM))
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .hover(|style| style.bg(rgba(theme::hover())))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let parent = std::path::Path::new(&path)
                        .parent()
                        .map(|parent| parent.to_string_lossy().to_string())
                        .unwrap_or_else(|| path.clone());
                    this.navigate(parent, cx);
                    this.pane_mut().selection = vec![path.clone()];
                    this.pane_mut().anchor = None;
                    this.set_page(AppPage::Explorer, cx);
                }))
                .child(icons::icon(icons::FILE, 13., theme::slate()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::text_soft()))
                        .child(file.path.clone()),
                )
                .child(
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(rgba(theme::border_soft()))
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::muted()))
                        .child(dfe_vfs::snapshot::format_age(file.modified)),
                )
                .child(
                    div()
                        .w(px(80.))
                        .text_right()
                        .font_features(ui::tnum())
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::muted()))
                        .child(format_bytes(file.size)),
                ),
        );
    }
    card
}

fn categorize(scan: &ScanResult) -> Vec<(&'static str, u64, u32)> {
    let mut categories: Vec<(&'static str, u64, u32)> = if dfe_vfs::is_drive_root(&scan.root.path) {
        let mut user = 0u64;
        let mut system = 0u64;
        let mut recycle = 0u64;
        let mut other = 0u64;
        for child in &scan.root.children {
            let size = child.size;
            match child.name.to_ascii_lowercase().as_str() {
                "$recycle.bin" => recycle = recycle.saturating_add(size),
                "users" => user = user.saturating_add(size),
                "windows"
                | "program files"
                | "program files (x86)"
                | "programdata"
                | "system volume information" => system = system.saturating_add(size),
                _ => other = other.saturating_add(size),
            }
        }
        vec![
            ("User files", user, theme::accent()),
            ("System & apps", system, theme::violet()),
            ("Recycle bin", recycle, theme::emerald()),
            ("Other", other, theme::slate()),
        ]
    } else {
        // Inside a folder, group by what the files are instead of by folder.
        let mut images = 0u64;
        let mut videos = 0u64;
        let mut audio = 0u64;
        let mut documents = 0u64;
        let mut archives = 0u64;
        let mut code = 0u64;
        let mut other = 0u64;
        for child in &scan.root.children {
            let size = child.size;
            if child.is_dir {
                other = other.saturating_add(size);
                continue;
            }
            let extension = child
                .name
                .rsplit_once('.')
                .map(|(_, extension)| extension.to_ascii_lowercase())
                .unwrap_or_default();
            let bucket = match extension.as_str() {
                "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "svg" | "ico" | "avif"
                | "heic" | "tiff" | "tif" | "psd" => &mut images,
                "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "m4v" | "flv" | "mpg" | "mpeg" => {
                    &mut videos
                }
                "mp3" | "flac" | "wav" | "ogg" | "opus" | "m4a" | "aac" | "wma" => &mut audio,
                "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "rtf"
                | "csv" | "odt" | "ods" => &mut documents,
                "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "bz2" | "iso" | "cab" => &mut archives,
                "exe" | "dll" | "msi" | "msix" | "appx" | "rs" | "js" | "ts" | "py" | "cpp"
                | "c" | "h" | "java" | "cs" | "go" | "json" | "toml" | "yaml" | "yml" | "html"
                | "css" | "sh" | "bat" | "cmd" => &mut code,
                _ => &mut other,
            };
            *bucket = bucket.saturating_add(size);
        }
        vec![
            ("Images", images, theme::accent()),
            ("Videos", videos, theme::violet()),
            ("Audio", audio, theme::emerald()),
            ("Documents", documents, theme::amber()),
            ("Archives", archives, theme::rose()),
            ("Apps & code", code, theme::slate()),
            ("Other", other, 0xeae3f8),
        ]
    };
    categories.retain(|(_, size, _)| *size > 0);
    categories
}

fn health_badge(label: String, background: u32, foreground: u32) -> Div {
    div()
        .flex_none()
        .rounded_full()
        .px_2()
        .py_0p5()
        .bg(rgb(background))
        .text_size(px(theme::FONT_TINY))
        .text_color(rgb(foreground))
        .child(label)
}

fn scanning_note(path: &str) -> Div {
    div()
        .h(px(120.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .child(
            div()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::muted()))
                .child("Reading the folder tree\u{2026}"),
        )
        .child(
            div()
                .max_w(px(420.))
                .truncate()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::faint()))
                .child(path.to_string()),
        )
}

fn empty_note(cx: &mut Context<ExplorerApp>) -> Div {
    div()
        .h(px(120.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .child(
            div()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::faint()))
                .child("Nothing scanned yet"),
        )
        .child(
            ui::pill_button("storage-empty-scan", "Scan", icons::ROTATE_CW)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.start_scan(cx))),
        )
}
