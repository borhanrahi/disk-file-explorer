//! Disk analyzer page: scan metrics, folder table, extension breakdown, and the
//! treemap / sunburst / largest-files visualizations.

use dfe_vfs::snapshot::{self, FolderDelta};
use dfe_vfs::{ScanNode, ScanResult};
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, MouseButton, MouseDownEvent,
    ParentElement, PathBuilder, Stateful, StatefulInteractiveElement, Styled, canvas, div,
    point, prelude::*, px, relative, rgb, rgba,
};

use crate::app::{AnalyzerView, AppPage, ContextMenuState, ExplorerApp, same_path};
use crate::icons;
use crate::state::format_bytes;
use crate::{theme, ui};

/// Pastel surfaces shared by the treemap, the sunburst and the extension pills.
const PALETTE: [u32; 6] = [
    theme::FOLDER_PERIWINKLE,
    theme::FOLDER_AMBER,
    theme::FOLDER_ROSE,
    theme::FOLDER_MINT,
    0xeae3f8,
    0xffe3d4,
];

impl ExplorerApp {
    pub(crate) fn open_disk_analyzer(&mut self, cx: &mut Context<Self>) {
        self.set_page(AppPage::DiskAnalyzer, cx);
        self.start_scan(cx);
        self.start_junk_scan(cx);
        self.maybe_offer_elevation(cx);
    }

    /// Once per session, offer the elevated restart when the analyzer lands on
    /// a drive root this process cannot read.
    fn maybe_offer_elevation(&mut self, cx: &mut Context<Self>) {
        // Only Windows needs admin rights, for the raw NTFS volume read.
        if !cfg!(windows) || self.elevate_asked || self.page != AppPage::DiskAnalyzer {
            return;
        }
        let path = self.current_path();
        if dfe_vfs::is_drive_root(&path) && !dfe_vfs::has_volume_access(&path) {
            self.elevate_asked = true;
            self.elevate_prompt = true;
            cx.notify();
        }
    }

    pub(crate) fn disk_analyzer_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let path = self.current_path();
        let body: AnyElement = if self.scan_running {
            let detail = match self.scan_progress_view {
                Some((files, dirs, bytes)) if bytes > 0 => format!(
                    "{} \u{b7} {} files \u{b7} {} folders",
                    format_bytes(bytes),
                    files,
                    dirs
                ),
                Some((files, dirs, _)) if files + dirs > 0 => {
                    format!("{files} files \u{b7} {dirs} folders \u{b7} {path}")
                }
                _ => path.clone(),
            };
            centered_note(
                icons::HARD_DRIVE,
                "Reading the folder tree\u{2026}",
                &detail,
                theme::ACCENT_SOFT,
            )
        } else if let Some(scan) = self.scan.clone() {
            self.analyzer_body(&scan, cx)
        } else {
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .child(icons::icon(icons::HARD_DRIVE, 34., theme::FAINT))
                .child(
                    div()
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::MUTED))
                        .child("Nothing scanned yet"),
                )
                .child(
                    ui::pill_button("analyzer-empty-scan", "Scan", icons::ROTATE_CW).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.start_scan(cx)),
                    ),
                )
                .into_any_element()
        };

        div()
            .id("disk-analyzer")
            .size_full()
            .overflow_y_scroll().scrollbar_width(px(8.))
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            .child(body)
    }

    fn analyzer_body(&mut self, scan: &ScanResult, cx: &mut Context<Self>) -> AnyElement {
        let path = self.current_path();
        let changes = self.scan_changes.clone();
        let diff = changes
            .as_ref()
            .map(|(age, total, _)| (age.as_str(), *total));
        // A drive root that fell back to the walk means no volume access.
        let needs_admin = cfg!(windows)
            && !dfe_vfs::is_elevated()
            && !scan.source_mft
            && dfe_vfs::is_drive_root(&path)
            && !dfe_vfs::has_volume_access(&path);
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(self.analyzer_header(scan, &path, diff, cx))
            .when(needs_admin, |page| page.child(self.elevate_banner(cx)))
            .child(self.kpi_strip(scan, diff))
            .when(!scan.skipped.is_empty(), |page| {
                page.child(skipped_card(scan))
            })
            .child(
                div()
                    .flex()
                    .gap_3()
                    .items_start()
                    .child(div().flex_1().min_w_0().child(self.folder_table(scan, cx)))
                    .child(
                        div()
                            .w(px(280.))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(extension_card(scan))
                            .when_some(changes.map(|(age, _, deltas)| (age, deltas)), |column, (age, deltas)| {
                                column.child(changes_card(&age, &deltas))
                            }),
                    ),
            )
            .child(match self.analyzer_view {
                AnalyzerView::Treemap => treemap_panel(&scan.root),
                AnalyzerView::Sunburst => sunburst_panel(scan),
                AnalyzerView::Largest => largest_panel(scan, cx),
            })
            .into_any_element()
    }

    /// Recompute the delta against the saved snapshot once per scan, never on
    /// every frame: walking the whole tree inside render is what made the page
    /// sluggish on a drive-sized scan.
    pub(crate) fn refresh_analyzer_changes(&mut self, path: &str) {
        let changes = match (self.scan.as_ref(), self.snapshot.as_ref()) {
            (Some(scan), Some(before)) => {
                let after = snapshot::from_scan(scan, path);
                Some((
                    snapshot::format_age(before.taken),
                    scan.total as i64 - before.total as i64,
                    snapshot::diff(before, &after),
                ))
            }
            _ => None,
        };
        self.scan_changes = changes;
    }

    /// Right-click menu for an analyzer row, without leaving the page.
    fn show_menu_for(&mut self, path: String, event: &MouseDownEvent, cx: &mut Context<Self>) {
        self.context_menu = Some(ContextMenuState {
            x: f32::from(event.position.x),
            y: f32::from(event.position.y),
            has_target: true,
            target: Some(path),
        });
        cx.notify();
    }

    /// Offer an elevated restart; the app itself never requires admin.
    fn elevate_banner(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .rounded(px(theme::RADIUS_LG))
            .bg(rgb(theme::FOLDER_AMBER))
            .p_3()
            .flex()
            .items_center()
            .gap_3()
            .child(icons::icon(icons::SHIELD_ALERT, 16., theme::ON_FOLDER_AMBER))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .text_size(px(theme::FONT_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::ON_FOLDER_AMBER))
                            .child("Administrator rights unlock the $MFT scan"),
                    )
                    .child(
                        div()
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::ON_FOLDER_AMBER))
                            .opacity(0.8)
                            .child("Without them this drive is walked folder by folder: slower, and protected system files are skipped."),
                    ),
            )
            .child(
                ui::pill_button(
                    "elevate-banner",
                    "Read with administrator",
                    icons::SHIELD_ALERT,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if this.just_activated() {
                        return;
                    }
                    this.elevate_scan(cx);
                })),
            )
    }

    /// The modal version of the offer, shown once when the analyzer opens on a
    /// drive without admin rights.
    pub(crate) fn elevate_modal(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let junk = self.page == AppPage::JunkCleaner;
        let uninstaller = self.page == AppPage::Uninstaller;
        div()
            .id("elevate-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme::SCRIM))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.elevate_prompt = false;
                cx.notify();
            }))
            .child(
                div()
                    .id("elevate-panel")
                    .w(px(470.))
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
                                        icons::SHIELD_ALERT,
                                        16.,
                                        theme::ON_FOLDER_AMBER,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::FONT_HEADLINE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT))
                                    .child(if junk || uninstaller {
                                        "Restart with administrator rights?"
                                    } else {
                                        "Read this drive with $MFT?"
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::MUTED))
                            .child(if junk {
                                "Some cleanup targets are protected: Windows update cache, logs, Prefetch, Windows.old and Defender leftovers. Administrator rights let the Junk Cleaner remove them; the app reopens on the same page."
                            } else if uninstaller {
                                "Some leftovers live in protected places: registry keys under HKLM, Program Files and other users AppData. Administrator rights let the Deep Uninstaller remove them; the app reopens on the same page."
                            } else {
                                "The analyzer can read the NTFS Master File Table directly: every file, hidden and system ones included, in seconds. That needs administrator rights."
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::FAINT))
                            .child(if junk {
                                "Without them those protected items are skipped."
                            } else if uninstaller {
                                "Without them those protected leftovers are skipped."
                            } else {
                                "Without them the drive is walked folder by folder - slower, and protected system files are skipped."
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .pt_2()
                            .child(div().flex_1())
                            .child(
                                ui::pill_button("elevate-continue", "Continue without", icons::X)
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _, cx| {
                                            this.elevate_prompt = false;
                                            cx.notify();
                                        },
                                    )),
                            )
                            .child(
                                ui::pill_button(
                                    "elevate-restart",
                                    "Read with administrator",
                                    icons::SHIELD_ALERT,
                                )
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        if this.just_activated() {
                                            return;
                                        }
                                        this.elevate_scan(cx);
                                    },
                                )),
                            ),
                    ),
            )
    }

    /// Read this drive through a short-lived elevated helper, the way Prune
    /// does it: one UAC prompt, the tree comes back to this window, and the
    /// page, path and scroll survive. Restarting the whole app lost all of
    /// that, and the relaunch could land on the wrong page.
    pub(crate) fn elevate_scan(&mut self, cx: &mut Context<Self>) {
        if dfe_vfs::is_elevated() {
            self.rescan(cx);
            return;
        }
        let target = self.current_path();
        let Some(dir) = dfe_vfs::data_dir() else {
            self.notice = Some("No local data directory for the helper".to_string());
            cx.notify();
            return;
        };
        self.elevate_prompt = false;
        self.elevated_read = true;
        if self.scan.is_none() {
            self.scan_running = true;
        }
        self.notice = Some("Waiting for administrator rights\u{2026}".to_string());
        self.elevate_task = Some(cx.spawn(async move |this, cx| {
            let path = target.clone();
            let out = dir.join(format!("helper-scan-{}.json", std::process::id()));
            let result = cx
                .background_spawn(async move {
                    let exe = std::env::current_exe().ok()?;
                    let exe = exe.to_str()?;
                    let args = [
                        "--mft-helper".to_string(),
                        path.clone(),
                        out.to_string_lossy().into_owned(),
                    ];
                    if !dfe_vfs::run_elevated(exe, &args) {
                        let _ = std::fs::remove_file(&out);
                        return None;
                    }
                    let text = std::fs::read_to_string(&out).ok();
                    let _ = std::fs::remove_file(&out);
                    dfe_vfs::cache::decode_public(&text?)
                })
                .await;
            this.update(cx, |this, cx| {
                this.elevated_read = false;
                match result {
                    Some(scan) => {
                        let cached_name = scan.root.path.clone();
                        dfe_vfs::cache::save(&scan);
                        this.scan = Some(scan);
                        this.scan_running = false;
                        this.scan_progress = None;
                        this.scan_progress_view = None;
                        this.elevate_asked = true;
                        if same_path(&this.current_path(), &target) {
                            this.refresh_analyzer_changes(&target);
                        }
                        this.notice = Some(format!("{cached_name} read with administrator rights"));
                    }
                    None => {
                        this.scan_running = false;
                        this.notice = Some("Administrator read was cancelled".to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(crate) fn restart_elevated(&mut self, cx: &mut Context<Self>) {
        let junk_cleaner = self.page == AppPage::JunkCleaner;
        let uninstaller = self.page == AppPage::Uninstaller;
        let target = shell_argument(&self.current_path());
        self.elevate_prompt = false;
        self.notice = Some("Requesting administrator rights\u{2026}".to_string());
        // ShellExecuteW pumps COM messages; running it on the UI thread would
        // re-enter GPUI and abort the app. Do it from a background task.
        self.elevate_task = Some(cx.spawn(async move |this, cx| {
            let launched = cx
                .background_spawn(async move {
                    if junk_cleaner {
                        dfe_vfs::relaunch_elevated(&["--junk-cleaner"])
                    } else if uninstaller {
                        dfe_vfs::relaunch_elevated(&["--uninstaller"])
                    } else {
                        dfe_vfs::relaunch_elevated(&["--disk-analyzer", &target])
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                if launched {
                    // The elevated instance is up; keep a single window.
                    cx.quit();
                } else {
                    this.notice = Some("Administrator restart was cancelled".to_string());
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    fn export_csv(&mut self, cx: &mut Context<Self>) {
        let Some(scan) = self.scan.as_ref() else {
            return;
        };
        let csv = scan_csv(scan);
        let Some(dir) = dfe_vfs::data_dir().map(|dir| dir.join("reports")) else {
            self.notice = Some("No data directory to export into".to_string());
            cx.notify();
            return;
        };
        let _ = std::fs::create_dir_all(&dir);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or(0);
        let path = dir.join(format!(
            "{}-{stamp}.csv",
            scan.root.name.replace([':', '\\', '/'], "_")
        ));
        match std::fs::write(&path, csv) {
            Ok(()) => self.notice = Some(format!("Exported to {}", path.to_string_lossy())),
            Err(error) => self.notice = Some(format!("Export failed: {error}")),
        }
        cx.notify();
    }

    fn save_snapshot(&mut self, cx: &mut Context<Self>) {
        let Some(scan) = self.scan.as_ref() else {
            return;
        };
        let path = self.current_path();
        let snapshot = snapshot::from_scan(scan, &path);
        match snapshot::save(&snapshot) {
            Ok(()) => {
                self.snapshot = Some(snapshot);
                self.refresh_analyzer_changes(&path);
                self.notice = Some(format!("Snapshot saved for {path}"));
            }
            Err(error) => self.notice = Some(format!("Could not save snapshot: {error}")),
        }
        cx.notify();
    }

    fn analyzer_header(
        &mut self,
        scan: &ScanResult,
        path: &str,
        diff: Option<(&str, i64)>,
        cx: &mut Context<Self>,
    ) -> Div {
        // A cached tree reports what the read cost; a scan reports the walk.
        let taken = seconds_label(scan.elapsed);
        let elapsed = if scan.cached {
            format!("read {taken}")
        } else if scan.source_mft {
            format!("$MFT {taken}")
        } else {
            taken
        };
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
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(chip(elapsed, theme::FOLDER_MINT, theme::ON_FOLDER_MINT))
                            .when(scan.cached, |row| {
                                row.child(chip(
                                    match scan.index_age {
                                        Some(age) => format!("cached \u{b7} {}", age_label(age)),
                                        None => "cached".to_string(),
                                    },
                                    theme::FOLDER_MINT,
                                    theme::ON_FOLDER_MINT,
                                ))
                            })
                            .when(scan.truncated, |row| {
                                row.child(chip(
                                    "entry limit hit".to_string(),
                                    theme::FOLDER_AMBER,
                                    theme::ON_FOLDER_AMBER,
                                ))
                            })
                            .when(scan.errors > 0, |row| {
                                row.child(chip(
                                    format!("{} unreadable", scan.errors),
                                    theme::FOLDER_ROSE,
                                    theme::ON_FOLDER_ROSE,
                                ))
                            })
                            .when_some(diff, |row, (age, delta)| {
                                let (background, foreground) = if delta > 0 {
                                    (theme::FOLDER_AMBER, theme::ON_FOLDER_AMBER)
                                } else {
                                    (theme::FOLDER_MINT, theme::ON_FOLDER_MINT)
                                };
                                row.child(chip(
                                    format!("{} since {age}", signed_bytes(delta)),
                                    background,
                                    foreground,
                                ))
                            }),
                    )
                    .child(
                        div()
                            .font_family(theme::DISPLAY_FONT)
                            .text_size(px(theme::FONT_DISPLAY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT))
                            .child("Disk Analyzer"),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(theme::FONT_META))
                            .text_color(rgb(theme::MUTED))
                            .child(format!(
                                "{} files \u{b7} {} folders \u{b7} {} \u{b7} {}",
                                scan.files,
                                scan.dirs,
                                format_bytes(scan.total),
                                path
                            )),
                    )
                    .child(div().pt_1().child(self.drive_selector(cx))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.view_switcher(cx))
                    .child(
                        ui::pill_button("analyzer-export", "Export CSV", icons::DOWNLOAD).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.export_csv(cx)),
                        ),
                    )
                    .child(
                        ui::pill_button("analyzer-snapshot", "Save snapshot", icons::CHECK).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.save_snapshot(cx)),
                        ),
                    )
                    .child(
                        ui::pill_button("analyzer-rescan", "Rescan", icons::ROTATE_CW).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.rescan(cx)),
                        ),
                    ),
            )
    }

    /// Drive pills shared by the analyzer and storage pages: letter plus free
    /// space, so the drive you are looking at is the first thing you see.
    pub(crate) fn drive_selector(&mut self, cx: &mut Context<Self>) -> Div {
        let current = self.current_path();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .children(self.drives.clone().into_iter().enumerate().map(|(index, drive)| {
                let mount = drive.mount_point.clone();
                let active = same_path(&current, &mount);
                let letter = drive.name.clone();
                let free = format_bytes(drive.free_bytes);
                div()
                    .id(("analyzer-drive", index))
                    .h(px(30.))
                    .px_3()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .cursor_pointer()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::FONT_TINY))
                    .text_color(if active {
                        rgb(theme::ON_ACCENT)
                    } else {
                        rgb(theme::MUTED)
                    })
                    .when(active, |pill| pill.bg(rgb(theme::ACCENT)))
                    .when(!active, |pill| {
                        pill.bg(rgb(theme::PANEL))
                            .hover(|style| style.bg(rgba(theme::HOVER_STRONG)))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.navigate(mount.clone(), cx);
                        this.maybe_offer_elevation(cx);
                        this.start_scan(cx);
                    }))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(letter))
                    .child(div().opacity(0.75).child(format!("{free} free")))
            }))
    }

    /// The four-card summary strip under the header.
    fn kpi_strip(&mut self, scan: &ScanResult, diff: Option<(&str, i64)>) -> Div {
        let path = self.current_path();
        let drive = self.drives.iter().find(|drive| {
            path.to_ascii_lowercase()
                .starts_with(&drive.mount_point.to_ascii_lowercase())
        });
        let measured = if scan.allocated > 0 {
            scan.allocated
        } else {
            scan.total
        };
        let (allocated_detail, allocated_value) = match drive {
            Some(drive) if drive.total_bytes > 0 => (
                format!(
                    "{:.0}% of {}{}",
                    measured as f32 / drive.total_bytes as f32 * 100.,
                    format_bytes(drive.total_bytes),
                    scan.volume_used
                        .map(|used| format!(" \u{b7} {} used", format_bytes(used)))
                        .unwrap_or_default()
                ),
                format_bytes(measured),
            ),
            _ => ("Scanned folder total".to_string(), format_bytes(measured)),
        };
        let (diff_value, diff_detail, diff_background, diff_foreground) = match diff {
            Some((age, delta)) => (
                signed_bytes(delta),
                format!("Since a snapshot {age}"),
                theme::FOLDER_ROSE,
                theme::ON_FOLDER_ROSE,
            ),
            None => (
                "No baseline".to_string(),
                "Save a snapshot to compare".to_string(),
                theme::FOLDER_ROSE,
                theme::ON_FOLDER_ROSE,
            ),
        };
        let junk_total: u64 = self.junk_stats.iter().map(|(_, _, size)| *size).sum();
        let junk_value = if self.junk_scanning && self.junk_stats.is_empty() {
            "Scanning\u{2026}".to_string()
        } else {
            format_bytes(junk_total)
        };
        let junk_detail = if self.junk_stats.is_empty() {
            "Nothing to clean".to_string()
        } else {
            format!("{} locations \u{b7} safe to clean", self.junk_stats.len())
        };
        div()
            .flex()
            .flex_wrap()
            .gap_3()
            .child(kpi_card(
                if scan.cached { "Index read" } else { "Scan time" },
                seconds_label(scan.elapsed),
                format!(
                    "{} files indexed{}",
                    scan.files,
                    match (scan.cached, scan.index_age) {
                        (true, Some(age)) => format!(" \u{b7} index {} old", age_label(age)),
                        (true, None) => " \u{b7} from index".to_string(),
                        _ => String::new(),
                    }
                ),
                theme::FOLDER_PERIWINKLE,
                theme::ON_FOLDER_PERIWINKLE,
            ))
            .child(kpi_card(
                "Allocated space",
                allocated_value,
                allocated_detail,
                theme::FOLDER_AMBER,
                theme::ON_FOLDER_AMBER,
            ))
            .child(kpi_card(
                "Snapshot diff",
                diff_value,
                diff_detail,
                diff_background,
                diff_foreground,
            ))
            .child(kpi_card(
                "Junk presets",
                junk_value,
                junk_detail,
                theme::FOLDER_MINT,
                theme::ON_FOLDER_MINT,
            ))
    }

    fn view_switcher(&mut self, cx: &mut Context<Self>) -> Div {
        let pill = |index: usize,
                    label: &'static str,
                    view: AnalyzerView,
                    current: AnalyzerView,
                    cx: &mut Context<Self>| {
            div()
                .id(("analyzer-view", index))
                .h(px(28.))
                .px_3()
                .rounded_full()
                .flex()
                .items_center()
                .cursor_pointer()
                .text_size(px(theme::FONT_UI))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if view == current {
                    rgb(theme::ON_ACCENT)
                } else {
                    rgb(theme::MUTED)
                })
                .when(view == current, |tab| tab.bg(rgb(theme::ACCENT)))
                .when(view != current, |tab| {
                    tab.hover(|style| style.bg(rgba(theme::HOVER)))
                })
                .active(|style| style.opacity(0.85))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.analyzer_view = view;
                    cx.notify();
                }))
                .child(label)
        };
        let current = self.analyzer_view;
        div()
            .h(px(36.))
            .px_1()
            .rounded_full()
            .bg(rgb(theme::PANEL))
            .flex()
            .items_center()
            .gap_1()
            .child(pill(0, "Treemap", AnalyzerView::Treemap, current, cx))
            .child(pill(1, "Sunburst", AnalyzerView::Sunburst, current, cx))
            .child(pill(2, "Largest files", AnalyzerView::Largest, current, cx))
    }

    fn folder_table(&mut self, scan: &ScanResult, cx: &mut Context<Self>) -> Div {
        let mut folders = Vec::new();
        collect_folders(&scan.root, &mut folders);
        folders.sort_by(|a, b| b.size.cmp(&a.size));
        folders.truncate(8);
        let total = scan.total.max(1);

        let mut card = div()
            .rounded(px(theme::RADIUS_LG))
            .bg(rgb(theme::PANEL))
            .p_3()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .pb_1()
                    .text_size(px(theme::FONT_TINY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::FAINT))
                    .child(div().flex_1().min_w_0().child("FOLDER"))
                    .child(div().w(px(150.)).child("% OF DRIVE"))
                    .child(div().w(px(90.)).text_right().child("SIZE"))
                    .child(div().w(px(70.)).text_right().child("FILES")),
            );

        if folders.is_empty() {
            card = card.child(
                div()
                    .px_2()
                    .py_3()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::FAINT))
                    .child("No subfolders here."),
            );
        }

        for (index, folder) in folders.into_iter().enumerate() {
            let percent = folder.size as f32 / total as f32;
            let color = PALETTE[index % PALETTE.len()];
            let open_path = folder.path.clone();
            let menu_path = folder.path.clone();
            card = card.child(
                div()
                    .id(("analyzer-folder", index))
                    .h(px(34.))
                    .px_2()
                    .rounded(px(theme::RADIUS_SM))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgba(theme::HOVER)))
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            // A click that started on the admin offer must not
                            // finish on a row that moved under the pointer.
                            if this.elevated_read || this.just_activated() {
                                return;
                            }
                            this.scan_open = false;
                            this.navigate(open_path.clone(), cx);
                            this.set_page(AppPage::Explorer, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                            this.show_menu_for(menu_path.clone(), event, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(icons::icon(icons::FOLDER, 14., theme::AMBER))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::TEXT_SOFT))
                            .child(folder.path.clone()),
                    )
                    .child(
                        div()
                            .w(px(150.))
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(84.))
                                    .h(px(6.))
                                    .rounded_full()
                                    .overflow_hidden()
                                    .bg(rgba(theme::TRACK))
                                    .child(
                                        div()
                                            .h_full()
                                            .rounded_full()
                                            .bg(rgb(if index == 0 { theme::ACCENT } else { color }))
                                            .w(relative(percent)),
                                    ),
                            )
                            .child(
                                div()
                                    .font_features(ui::tnum())
                                    .text_size(px(theme::FONT_TINY))
                                    .text_color(rgb(theme::MUTED))
                                    .child(format!("{:.1}%", percent * 100.)),
                            ),
                    )
                    .child(
                        div()
                            .w(px(90.))
                            .text_right()
                            .font_features(ui::tnum())
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::TEXT))
                            .child(format_bytes(folder.size)),
                    )
                    .child(
                        div()
                            .w(px(70.))
                            .text_right()
                            .font_features(ui::tnum())
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::FAINT))
                            .child(folder.files.to_string()),
                    ),
            );
        }
        card
    }
}

fn extension_card(scan: &ScanResult) -> Div {
    let mut card = div()
        .rounded(px(theme::RADIUS_LG))
        .bg(rgb(theme::PANEL))
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .child(ui::section_label("BY EXTENSION"));
    if scan.extensions.is_empty() {
        card = card.child(
            div()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::FAINT))
                .child("No files scanned."),
        );
    }
    for (index, stat) in scan.extensions.iter().take(8).enumerate() {
        let color = PALETTE[index % PALETTE.len()];
        card = card.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(rgb(color))
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::TEXT_SOFT))
                        .child(format!(".{}", stat.extension)),
                )
                .child(
                    div()
                        .flex_1()
                        .text_right()
                        .font_features(ui::tnum())
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::MUTED))
                        .child(format_bytes(stat.size)),
                ),
        );
    }
    card
}

fn treemap_panel(root: &ScanNode) -> Div {
    div()
        .h(px(260.))
        .w_full()
        .rounded(px(theme::RADIUS_LG))
        .bg(rgb(theme::PANEL))
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .child(ui::section_label("TREEMAP"))
        .child(
            div()
                .flex_1()
                .min_h_0()
                .child(treemap(root, 0)),
        )
}

fn treemap(node: &ScanNode, depth: usize) -> Div {
    let total = node.size.max(1) as f32;
    let row = depth % 2 == 0;
    let mut container = div().size_full().flex().gap_0p5();
    container = if row {
        container.flex_row()
    } else {
        container.flex_col()
    };
    for (index, child) in node
        .children
        .iter()
        .filter(|child| child.size > 0)
        .take(8)
        .enumerate()
    {
        let fraction = (child.size as f32 / total).clamp(0.04, 1.);
        let color = PALETTE[(index + depth) % PALETTE.len()];
        let mut cell = div()
            .flex_none()
            .overflow_hidden()
            .rounded(px(theme::RADIUS_SM))
            .bg(rgb(color))
            .p_1()
            .flex()
            .flex_col()
            .gap_1();
        cell = if row {
            cell.w(relative(fraction)).h_full()
        } else {
            cell.h(relative(fraction)).w_full()
        };
        if fraction > 0.06 {
            cell = cell.child(
                div()
                    .truncate()
                    .text_size(px(theme::FONT_TINY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT))
                    .child(child.name.clone()),
            );
        }
        if depth < 2 && !child.children.is_empty() {
            cell = cell.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(treemap(child, depth + 1)),
            );
        }
        container = container.child(cell);
    }
    container
}

#[derive(Clone)]
struct RingSegment {
    start: f32,
    end: f32,
    inner: f32,
    outer: f32,
    color: u32,
}

fn sunburst_panel(scan: &ScanResult) -> Div {
    let segments = sunburst_segments(scan);
    let legend: Vec<(String, u64, u32)> = scan
        .root
        .children
        .iter()
        .take(6)
        .enumerate()
        .map(|(index, child)| {
            (
                child.name.clone(),
                child.size,
                PALETTE[index % PALETTE.len()],
            )
        })
        .collect();

    div()
        .h(px(260.))
        .w_full()
        .rounded(px(theme::RADIUS_LG))
        .bg(rgb(theme::PANEL))
        .p_3()
        .flex()
        .gap_4()
        .child(
            div()
                .w(px(240.))
                .h_full()
                .flex_none()
                .child(
                    canvas(
                        move |_bounds, _window, _cx| segments,
                        |bounds, segments, window, _cx| {
                            let center_x = f32::from(bounds.origin.x)
                                + f32::from(bounds.size.width) / 2.0;
                            let center_y = f32::from(bounds.origin.y)
                                + f32::from(bounds.size.height) / 2.0;
                            let radius = f32::from(bounds.size.width)
                                .min(f32::from(bounds.size.height))
                                / 2.0;
                            for segment in &segments {
                                let points = ring_points(center_x, center_y, radius, segment);
                                let mut builder = PathBuilder::default();
                                builder.add_polygon(&points, true);
                                if let Ok(path) = builder.build() {
                                    window.paint_path(path, rgb(segment.color));
                                }
                            }
                        },
                    )
                    .size_full(),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(ui::section_label("SUNBURST"))
                .children(legend.into_iter().map(|(name, size, color)| {
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().size(px(8.)).rounded_full().bg(rgb(color)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(theme::FONT_UI))
                                .text_color(rgb(theme::TEXT_SOFT))
                                .child(name),
                        )
                        .child(
                            div()
                                .font_features(ui::tnum())
                                .text_size(px(theme::FONT_META))
                                .text_color(rgb(theme::MUTED))
                                .child(format_bytes(size)),
                        )
                })),
        )
}

fn largest_panel(scan: &ScanResult, cx: &mut Context<ExplorerApp>) -> Div {
    let max = scan
        .largest_files
        .first()
        .map(|file| file.size)
        .unwrap_or(1)
        .max(1);
    let mut panel = div()
        .rounded(px(theme::RADIUS_LG))
        .bg(rgb(theme::PANEL))
        .p_3()
        .flex()
        .flex_col()
        .gap_1()
        .child(ui::section_label("LARGEST FILES"));
    if scan.largest_files.is_empty() {
        panel = panel.child(
            div()
                .py_2()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::FAINT))
                .child("No files scanned."),
        );
    }
    for (index, file) in scan.largest_files.iter().take(10).enumerate() {
        let path = file.path.clone();
        let menu_path = file.path.clone();
        panel = panel.child(
            div()
                .id(("analyzer-largest", index))
                .h(px(32.))
                .px_2()
                .rounded(px(theme::RADIUS_SM))
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .hover(|style| style.bg(rgba(theme::HOVER)))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                        this.show_menu_for(menu_path.clone(), event, cx);
                        cx.stop_propagation();
                    }),
                )
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        if this.elevated_read || this.just_activated() {
                            return;
                        }
                        let parent = std::path::Path::new(&path)
                            .parent()
                            .map(|parent| parent.to_string_lossy().to_string())
                            .unwrap_or_else(|| path.clone());
                        this.navigate(parent, cx);
                        this.selection = vec![path.clone()];
                        this.anchor = None;
                        this.set_page(AppPage::Explorer, cx);
                        cx.notify();
                    }),
                )
                .child(icons::icon(icons::FILE, 13., theme::SLATE))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::TEXT_SOFT))
                        .child(file.path.clone()),
                )
                .child(
                    div()
                        .w(px(120.))
                        .h(px(4.))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(rgba(theme::TRACK))
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(rgb(theme::ACCENT))
                                .w(relative(file.size as f32 / max as f32)),
                        ),
                )
                .child(
                    div()
                        .w(px(80.))
                        .text_right()
                        .font_features(ui::tnum())
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::MUTED))
                        .child(format_bytes(file.size)),
                ),
        );
    }
    panel
}

fn sunburst_segments(scan: &ScanResult) -> Vec<RingSegment> {
    let total = scan.root.size.max(1) as f32;
    let mut segments = Vec::new();
    let mut angle = -std::f32::consts::FRAC_PI_2;

    let mut spans: Vec<(&ScanNode, f32)> = scan
        .root
        .children
        .iter()
        .filter(|child| child.size > 0)
        .take(8)
        .map(|child| (child, child.size as f32))
        .collect();
    let covered: f32 = spans.iter().map(|(_, size)| *size).sum();
    if covered < total {
        // The remainder is folded into an "Other" slice.
        spans.push((
            &scan.root,
            total - covered,
        ));
    }
    let span_total: f32 = spans.iter().map(|(_, size)| *size).sum();

    for (index, (node, size)) in spans.iter().enumerate() {
        let sweep = std::f32::consts::TAU * (size / span_total);
        let color = PALETTE[index % PALETTE.len()];
        segments.push(RingSegment {
            start: angle,
            end: angle + sweep,
            inner: 0.62,
            outer: 0.98,
            color,
        });
        if !node.children.is_empty() {
            let mut child_angle = angle;
            let parent_total = node.size.max(1) as f32;
            for (child_index, child) in node
                .children
                .iter()
                .filter(|child| child.size > 0)
                .take(5)
                .enumerate()
            {
                let child_sweep =
                    sweep * (child.size as f32 / parent_total).min(1.0);
                segments.push(RingSegment {
                    start: child_angle,
                    end: child_angle + child_sweep,
                    inner: 0.34,
                    outer: 0.6,
                    color: lighten(color, 0.35 + child_index as f32 * 0.04),
                });
                child_angle += child_sweep;
            }
        }
        angle += sweep;
    }
    segments
}

fn ring_points(center_x: f32, center_y: f32, radius: f32, segment: &RingSegment) -> Vec<gpui::Point<gpui::Pixels>> {
    let sweep = (segment.end - segment.start).abs();
    let steps = ((sweep / 0.12).ceil() as usize).max(2);
    let mut points = Vec::with_capacity((steps + 1) * 2);
    for step in 0..=steps {
        let angle = segment.start + (segment.end - segment.start) * step as f32 / steps as f32;
        points.push(point(
            px(center_x + radius * segment.outer * angle.cos()),
            px(center_y + radius * segment.outer * angle.sin()),
        ));
    }
    for step in (0..=steps).rev() {
        let angle = segment.start + (segment.end - segment.start) * step as f32 / steps as f32;
        points.push(point(
            px(center_x + radius * segment.inner * angle.cos()),
            px(center_y + radius * segment.inner * angle.sin()),
        ));
    }
    points
}

fn lighten(color: u32, amount: f32) -> u32 {
    let amount = amount.clamp(0., 1.);
    let mix = |channel: u32| {
        let value = channel as f32;
        (value + (255. - value) * amount) as u32
    };
    (mix((color >> 16) & 0xff) << 16) | (mix((color >> 8) & 0xff) << 8) | mix(color & 0xff)
}

fn collect_folders<'a>(node: &'a ScanNode, out: &mut Vec<&'a ScanNode>) {
    for child in &node.children {
        if child.is_dir {
            out.push(child);
            collect_folders(child, out);
        }
    }
}

fn changes_card(age: &str, deltas: &[FolderDelta]) -> Div {
    let mut card = div()
        .rounded(px(theme::RADIUS_LG))
        .bg(rgb(theme::PANEL))
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .child(ui::section_label("CHANGES"))
        .child(
            div()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::FAINT))
                .child(format!("against a snapshot from {age}")),
        );
    if deltas.is_empty() {
        card = card.child(
            div()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::FAINT))
                .child("Nothing changed."),
        );
    }
    for (index, delta) in deltas.iter().take(8).enumerate() {
        let change = delta.delta();
        let color = if change > 0 {
            theme::ROSE
        } else {
            theme::EMERALD
        };
        card = card.child(
            div()
                .id(("analyzer-change", index))
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::TEXT_SOFT))
                        .child(delta.path.clone()),
                )
                .child(
                    div()
                        .font_features(ui::tnum())
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(color))
                        .child(signed_bytes(change)),
                ),
        );
    }
    card
}

/// Quote a path for a Windows command line. A trailing separator must go:
/// `"C:\"` would escape the closing quote and arrive as `C:"`.
fn shell_argument(path: &str) -> String {
    let trimmed = path.trim_end_matches(['\\', '/']);
    // A drive root must keep its slash: `C:` means "wherever C: was last".
    let cleaned = if trimmed.len() == 2 && trimmed.ends_with(':') {
        format!("{trimmed}\\")
    } else {
        trimmed.to_string()
    };
    if cleaned.contains(' ') {
        format!("\"{cleaned}\"")
    } else {
        cleaned
    }
}

/// Every folder in the tree as CSV: path, logical size, allocated, files.
fn scan_csv(scan: &ScanResult) -> String {
    fn row(text: &mut String, node: &ScanNode) {
        text.push_str(&format!(
            "\"{}\",{},{},{}\n",
            node.path.replace('"', "\"\""),
            node.size,
            node.allocated,
            node.files
        ));
        for child in &node.children {
            if child.is_dir {
                row(text, child);
            }
        }
    }
    let mut text = String::from("path,size,allocated,files\n");
    row(&mut text, &scan.root);
    text
}

/// `480 ms` below a second, `2.10 s` above it.
fn seconds_label(elapsed: std::time::Duration) -> String {
    let seconds = elapsed.as_secs_f64();
    if seconds < 1.0 {
        let millis = (seconds * 1000.0).round().max(1.0) as u64;
        format!("{millis} ms")
    } else {
        format!("{seconds:.2} s")
    }
}

/// `45 s`, `12 m`, `3 h`, `2 d` for an index age in seconds.
fn age_label(seconds: u64) -> String {
    if seconds >= 86_400 {
        format!("{} d", seconds / 86_400)
    } else if seconds >= 3_600 {
        format!("{} h", seconds / 3_600)
    } else if seconds >= 60 {
        format!("{} m", seconds / 60)
    } else {
        format!("{seconds} s")
    }
}

fn signed_bytes(delta: i64) -> String {
    if delta >= 0 {
        format!("+{}", format_bytes(delta as u64))
    } else {
        format!("-{}", format_bytes(delta.unsigned_abs()))
    }
}

fn skipped_card(scan: &ScanResult) -> Div {
    div()
        .rounded(px(theme::RADIUS_LG))
        .bg(rgb(theme::PANEL))
        .p_3()
        .flex()
        .flex_col()
        .gap_1()
        .child(ui::section_label("UNREADABLE"))
        .child(
            div()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::FAINT))
                .child(format!(
                    "{} folders could not be read (access denied). Run the app as administrator to include them.",
                    scan.skipped.len()
                )),
        )
        .children(scan.skipped.iter().take(5).map(|path| {
            div()
                .truncate()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::MUTED))
                .child(path.clone())
        }))
}

fn kpi_card(
    label: &'static str,
    value: String,
    detail: String,
    background: u32,
    foreground: u32,
) -> Div {
    div()
        .flex_1()
        .min_w(px(190.))
        .h(px(96.))
        .rounded(px(theme::RADIUS_LG))
        .bg(rgb(background))
        .p_3()
        .flex()
        .flex_col()
        .justify_between()
        .gap_1()
        .child(
            div()
                .text_size(px(theme::FONT_TINY))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(foreground))
                .opacity(0.8)
                .child(label.to_uppercase()),
        )
        .child(
            div()
                .font_family(theme::DISPLAY_FONT)
                .text_size(px(theme::FONT_HEADLINE))
                .font_weight(FontWeight::SEMIBOLD)
                .font_features(ui::tnum())
                .text_color(rgb(foreground))
                .child(value),
        )
        .child(
            div()
                .truncate()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(foreground))
                .opacity(0.8)
                .child(detail),
        )
}

fn chip(label: String, background: u32, foreground: u32) -> Div {
    div()
        .px_2()
        .py_0p5()
        .rounded_full()
        .bg(rgb(background))
        .font_family(theme::MONO_FONT)
        .text_size(px(theme::FONT_TINY))
        .text_color(rgb(foreground))
        .child(label)
}

fn centered_note(icon: &'static [u8], title: &str, detail: &str, color: u32) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .child(icons::icon(icon, 34., color))
        .child(
            div()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::MUTED))
                .child(title.to_string()),
        )
        .child(
            div()
                .max_w(px(420.))
                .truncate()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::FAINT))
                .child(detail.to_string()),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{age_label, seconds_label, shell_argument};

    #[test]
    fn the_folder_table_exports_as_csv() {
        let root = std::env::temp_dir().join(format!("dfe-csv-{}", std::process::id()));
        let nested = root.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(root.join("a.txt"), b"12345").unwrap();
        std::fs::write(nested.join("b.txt"), b"123").unwrap();
        let scan = dfe_vfs::scan(root.to_str().unwrap());
        let csv = super::scan_csv(&scan);
        assert!(csv.starts_with("path,size,allocated,files\n"));
        assert!(csv.contains(&root.to_string_lossy().to_string()));
        assert!(csv.contains("nested"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn paths_are_quoted_for_the_relaunch() {
        // A drive root keeps its slash: `C:` alone is a relative path.
        assert_eq!(shell_argument("C:\\"), "C:\\");
        assert_eq!(shell_argument("C:\\Program Files"), "\"C:\\Program Files\"");
        assert_eq!(shell_argument("E:\\Work\\repo"), "E:\\Work\\repo");
    }

    #[test]
    fn elapsed_labels_read_like_a_person_wrote_them() {
        assert_eq!(seconds_label(std::time::Duration::from_millis(482)), "482 ms");
        assert_eq!(seconds_label(std::time::Duration::from_millis(2_100)), "2.10 s");
        assert_eq!(age_label(45), "45 s");
        assert_eq!(age_label(720), "12 m");
        assert_eq!(age_label(9_000), "2 h");
        assert_eq!(age_label(180_000), "2 d");
    }
}
