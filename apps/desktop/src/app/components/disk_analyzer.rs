//! Disk analyzer page: scan metrics, the expandable folder tree, extension
//! breakdown, and the treemap / sunburst / largest-files visualizations.

use std::collections::HashSet;

use dfe_vfs::snapshot::{self, FolderDelta};
use dfe_vfs::{ScanNode, ScanResult};
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, MouseButton, MouseDownEvent, ParentElement,
    PathBuilder, Stateful, StatefulInteractiveElement, Styled, canvas, div, point, prelude::*, px,
    relative, rgb, rgba,
};

use crate::app::{AnalyzerView, AppPage, ContextMenuState, ExplorerApp, TreeSort, same_path};
use crate::icons;
use crate::state::{format_bytes, format_date};
use crate::{theme, ui};

/// Pastel surfaces shared by the treemap, the sunburst and the extension pills.
fn palette() -> [u32; 6] {
    [
        theme::folder_periwinkle(),
        theme::folder_amber(),
        theme::folder_rose(),
        theme::folder_mint(),
        theme::folder_lilac(),
        theme::folder_peach(),
    ]
}

/// The readable ink for each palette surface.
fn palette_ink() -> [u32; 6] {
    [
        theme::on_folder_periwinkle(),
        theme::on_folder_amber(),
        theme::on_folder_rose(),
        theme::on_folder_mint(),
        theme::on_folder_lilac(),
        theme::on_folder_peach(),
    ]
}

/// Indent added per tree level.
const TREE_INDENT: f32 = 16.;
/// Width of the expand/collapse chevron slot.
const TREE_TOGGLE: f32 = 16.;
/// Folder children rendered under one folder before the rest are omitted.
const TREE_CHILD_CAP: usize = 100;
/// Hard ceiling on rendered rows so a fully expanded drive cannot freeze the page.
const TREE_ROW_CAP: usize = 1500;
/// Folder rows shown per page; the treemap is not paged.
const TREE_PAGE: usize = 20;
/// Nodes the filter may visit before it gives up on a huge tree.
const TREE_FILTER_VISIT_CAP: usize = 400_000;
const COL_PERCENT: f32 = 52.;
const COL_SIZE: f32 = 82.;
const COL_ALLOCATED: f32 = 82.;
const COL_ITEMS: f32 = 52.;
const COL_FILES: f32 = 52.;
const COL_FOLDERS: f32 = 52.;
const COL_MODIFIED: f32 = 112.;

impl ExplorerApp {
    pub(crate) fn open_disk_analyzer(&mut self, cx: &mut Context<Self>) {
        self.analyzer_path = Some(self.current_path());
        self.set_page(AppPage::DiskAnalyzer, cx);
        self.start_scan(cx);
        self.start_junk_scan(cx);
        self.maybe_offer_elevation(cx);
    }

    /// The sidebar's Disk Analyzer entry: come back to where the analyzer
    /// was, not to whatever folder the explorer last revealed.
    pub(crate) fn open_disk_analyzer_from_sidebar(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = analyzer_entry_path(
            self.page,
            self.analyzer_path.as_deref(),
            &self.current_path(),
        ) {
            self.navigate(path, cx);
        }
        self.open_disk_analyzer(cx);
    }

    /// Once per session, offer the elevated restart when the analyzer lands on
    /// a drive root this process cannot read.
    pub(crate) fn maybe_offer_elevation(&mut self, cx: &mut Context<Self>) {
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
        let scanning_here = self
            .scanning_path
            .as_deref()
            .is_some_and(|scanning| same_path(scanning, &path));
        let has_scan = self
            .scan
            .as_ref()
            .is_some_and(|scan| same_path(&scan.root.path, &path));
        let body: AnyElement = if has_scan {
            // Render against a local tree so no borrow of `self` is held, then
            // put it back. Cloning a drive-sized scan on every frame is what
            // made expanding a folder sluggish.
            let scan = self.scan.take().expect("scan was just checked");
            let body = self.analyzer_body(&scan, cx);
            self.scan = Some(scan);
            body
        } else if scanning_here {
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
                theme::accent_soft(),
            )
        } else {
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .child(icons::icon(icons::HARD_DRIVE, 34., theme::faint()))
                .child(
                    div()
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::muted()))
                        .child("Nothing scanned yet"),
                )
                .child(
                    ui::pill_button("analyzer-empty-scan", "Scan", icons::ROTATE_CW)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.start_scan(cx))),
                )
                .into_any_element()
        };

        div()
            .id("disk-analyzer")
            .size_full()
            .overflow_y_scroll()
            .scrollbar_width(px(8.))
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
            .child(self.kpi_strip(scan, diff, cx))
            .when(!scan.skipped.is_empty(), |page| {
                page.child(skipped_card(scan))
            })
            .child(
                div()
                    .flex()
                    .gap_3()
                    .items_start()
                    .child(div().flex_1().min_w_0().child(self.folder_tree(scan, cx)))
                    .child(
                        div()
                            .w(px(280.))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(extension_card(
                                scan,
                                self.analyzer_ext_filter.as_deref(),
                                cx,
                            ))
                            .when_some(
                                changes.map(|(age, _, deltas)| (age, deltas)),
                                |column, (age, deltas)| column.child(changes_card(&age, &deltas)),
                            ),
                    ),
            )
            .child(match self.analyzer_view {
                AnalyzerView::Treemap => self.treemap_panel(scan, cx),
                AnalyzerView::Sunburst => sunburst_panel(scan),
                AnalyzerView::Largest => largest_panel(
                    scan,
                    self.analyzer_ext_filter.as_deref(),
                    &self.analyzer_ext_files,
                    cx,
                ),
            })
            .into_any_element()
    }

    /// Recompute the delta against the saved snapshot once per scan, never on
    /// every frame: walking the whole tree inside render is what made the page
    /// sluggish on a drive-sized scan.
    pub(crate) fn refresh_analyzer_changes(&mut self, path: &str) {
        let changes = match (self.scan.as_ref(), self.snapshot.as_ref()) {
            (Some(scan), Some(before))
                if same_path(&scan.root.path, path) && same_path(&before.root, path) =>
            {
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
        self.context_menu = Some(ContextMenuState::new(
            f32::from(event.position.x),
            f32::from(event.position.y),
            true,
            Some(path),
        ));
        cx.notify();
    }

    /// Offer an elevated restart; the app itself never requires admin.
    fn elevate_banner(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .rounded(px(theme::RADIUS_LG))
            .bg(rgb(theme::folder_amber()))
            .p_3()
            .flex()
            .items_center()
            .gap_3()
            .child(icons::icon(icons::SHIELD_ALERT, 16., theme::on_folder_amber()))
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
                            .text_color(rgb(theme::on_folder_amber()))
                            .child("Administrator rights unlock the $MFT scan"),
                    )
                    .child(
                        div()
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::on_folder_amber()))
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
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme::scrim()))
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
                    .border_color(rgba(theme::border_strong()))
                    .bg(rgb(theme::popover()))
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
                                    .bg(rgb(theme::folder_amber()))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icons::icon(
                                        icons::SHIELD_ALERT,
                                        16.,
                                        theme::on_folder_amber(),
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::FONT_HEADLINE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::text()))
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
                            .text_color(rgb(theme::muted()))
                            .child(if junk {
                                "Some cleanup targets need administrator rights: Windows update cache, logs, Prefetch and other protected items. Cleaning them asks for elevation for that job only; the window never restarts."
                            } else if uninstaller {
                                "Some leftovers live in protected places: registry keys under HKLM, Program Files and other users AppData. Administrator rights let the Deep Uninstaller remove them; the app reopens on the same page."
                            } else {
                                "The analyzer can read the NTFS Master File Table directly: every file, hidden and system ones included, in seconds. That needs administrator rights."
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::faint()))
                            .child(if junk {
                                "Without approval those protected rules are skipped."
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
                                    if uninstaller {
                                        "Restart as administrator"
                                    } else {
                                        "Read with administrator"
                                    },
                                    icons::SHIELD_ALERT,
                                )
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        if this.just_activated() {
                                            return;
                                        }
                                        if this.page == AppPage::Uninstaller
                                            || this.page == AppPage::JunkCleaner
                                        {
                                            this.restart_elevated(cx);
                                        } else {
                                            this.elevate_scan(cx);
                                        }
                                    },
                                )),
                            ),
                    ),
            )
    }

    /// Read this drive through a short-lived elevated helper: one UAC
    /// prompt, the tree comes back to this window, and the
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
        // The elevated read replaces any ordinary scan still running here.
        self.cancel_scan();
        let have_scan = self
            .scan
            .as_ref()
            .is_some_and(|scan| same_path(&scan.root.path, &target));
        self.scanning_path = Some(target.clone());
        if !have_scan {
            self.scan_running = true;
        }
        let generation = self.scan_generation;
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
                    let text = text?;
                    let scan = dfe_vfs::cache::decode_public(&text)?;
                    // Hand the helper's text straight to the cache: decoding
                    // it once is already expensive, and re-encoding a whole
                    // drive tree on the way back would double the wait.
                    dfe_vfs::cache::adopt(&scan.root.path, &text);
                    Some(scan)
                })
                .await;
            this.update(cx, |this, cx| {
                this.elevated_read = false;
                let current = this.scan_generation == generation;
                if current
                    && this
                        .scanning_path
                        .as_deref()
                        .is_some_and(|scanning| same_path(scanning, &target))
                {
                    this.scanning_path = None;
                    this.scan_running = false;
                    this.scan_progress = None;
                    this.scan_progress_view = None;
                }
                match result {
                    Some(scan) => {
                        let cached_name = scan.root.path.clone();
                        this.elevate_asked = true;
                        // Only this folder's view takes the new tree.
                        if current
                            && same_path(&this.current_path(), &target)
                            && same_path(&scan.root.path, &target)
                        {
                            this.scan = Some(std::sync::Arc::new(scan));
                            this.refresh_analyzer_changes(&target);
                        }
                        this.notice = Some(format!("{cached_name} read with administrator rights"));
                    }
                    None => {
                        if current {
                            this.scan_running = false;
                        }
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
        if self.relaunching {
            return;
        }
        let junk_cleaner = self.page == AppPage::JunkCleaner;
        let uninstaller = self.page == AppPage::Uninstaller;
        let target = shell_argument(&self.current_path());
        self.relaunching = true;
        self.elevate_prompt = false;
        self.notice = Some("Requesting administrator rights\u{2026}".to_string());
        // ShellExecuteW pumps COM messages; running it on the UI thread would
        // re-enter GPUI and abort the app. Do it from a background task.
        self.elevate_task = Some(cx.spawn(async move |this, cx| {
            // Hand the single-instance slot over first, so the elevated
            // process starts at once instead of waiting for this one to exit.
            dfe_vfs::release_single_instance();
            let launched = cx
                .background_spawn(async move {
                    if junk_cleaner {
                        dfe_vfs::relaunch_elevated(&["--replace", "--junk-cleaner"])
                    } else if uninstaller {
                        dfe_vfs::relaunch_elevated(&["--replace", "--uninstaller"])
                    } else {
                        dfe_vfs::relaunch_elevated(&["--replace", "--disk-analyzer", &target])
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                if launched {
                    // The elevated instance is up; close this window so only
                    // one stays open. The watchdog makes sure the old process
                    // exits even when the platform quit is slow.
                    cx.quit();
                    std::thread::spawn(|| {
                        std::thread::sleep(std::time::Duration::from_millis(1200));
                        std::process::exit(0);
                    });
                } else {
                    // The user declined: take the slot back.
                    dfe_vfs::claim_single_instance(false);
                    this.relaunching = false;
                    this.notice = Some("Administrator restart was cancelled".to_string());
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    fn export_csv(&mut self, cx: &mut Context<Self>) {
        let current = self.current_path();
        let Some(scan) = self
            .scan
            .as_ref()
            .filter(|scan| same_path(&scan.root.path, &current))
        else {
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

    fn export_json(&mut self, cx: &mut Context<Self>) {
        let current = self.current_path();
        let Some(scan) = self
            .scan
            .as_ref()
            .filter(|scan| same_path(&scan.root.path, &current))
        else {
            return;
        };
        let json = scan.to_json();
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
            "{}-{stamp}.json",
            scan.root.name.replace([':', '\\', '/'], "_")
        ));
        match std::fs::write(&path, json) {
            Ok(()) => self.notice = Some(format!("Exported to {}", path.to_string_lossy())),
            Err(error) => self.notice = Some(format!("Export failed: {error}")),
        }
        cx.notify();
    }

    fn save_snapshot(&mut self, cx: &mut Context<Self>) {
        let current = self.current_path();
        let Some(scan) = self
            .scan
            .as_ref()
            .filter(|scan| same_path(&scan.root.path, &current))
        else {
            return;
        };
        let path = scan.root.path.clone();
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
                            .child(chip(elapsed, theme::folder_mint(), theme::on_folder_mint()))
                            .when(scan.cached, |row| {
                                row.child(chip(
                                    match scan.index_age {
                                        Some(age) => format!("cached \u{b7} {}", age_label(age)),
                                        None => "cached".to_string(),
                                    },
                                    theme::folder_mint(),
                                    theme::on_folder_mint(),
                                ))
                            })
                            .when(scan.truncated, |row| {
                                row.child(chip(
                                    "entry limit hit".to_string(),
                                    theme::folder_amber(),
                                    theme::on_folder_amber(),
                                ))
                            })
                            .when(scan.errors > 0, |row| {
                                row.child(chip(
                                    format!("{} unreadable", scan.errors),
                                    theme::folder_rose(),
                                    theme::on_folder_rose(),
                                ))
                            })
                            .when(scan.sparse > 0, |row| {
                                row.child(chip(
                                    format!("{} sparse", scan.sparse),
                                    theme::folder_periwinkle(),
                                    theme::on_folder_periwinkle(),
                                ))
                            })
                            .when(scan.compressed > 0, |row| {
                                row.child(chip(
                                    format!("{} compressed", scan.compressed),
                                    theme::folder_periwinkle(),
                                    theme::on_folder_periwinkle(),
                                ))
                            })
                            .when(scan.streams > 0, |row| {
                                row.child(chip(
                                    format!("{} extra streams", scan.streams),
                                    theme::folder_periwinkle(),
                                    theme::on_folder_periwinkle(),
                                ))
                            })
                            .when_some(diff, |row, (age, delta)| {
                                let (background, foreground) = if delta > 0 {
                                    (theme::folder_amber(), theme::on_folder_amber())
                                } else {
                                    (theme::folder_mint(), theme::on_folder_mint())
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
                            .text_color(rgb(theme::text()))
                            .child("Disk Analyzer"),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(theme::FONT_META))
                            .text_color(rgb(theme::muted()))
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
                        ui::pill_button("analyzer-export-json", "Export JSON", icons::DOWNLOAD)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.export_json(cx);
                            })),
                    )
                    .child(
                        ui::pill_button("analyzer-snapshot", "Save snapshot", icons::CHECK)
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.save_snapshot(cx)),
                            ),
                    )
                    .child(
                        ui::pill_button("analyzer-rescan", "Rescan", icons::ROTATE_CW)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.rescan(cx))),
                    ),
            )
    }

    /// Drive pills shared by the analyzer and storage pages: letter plus free
    /// space, so the drive you are looking at is the first thing you see.
    pub(crate) fn drive_selector(&mut self, cx: &mut Context<Self>) -> Div {
        let current = self.current_path();
        div().flex().flex_wrap().items_center().gap_1().children(
            self.drives
                .clone()
                .into_iter()
                .enumerate()
                .map(|(index, drive)| {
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
                            rgb(theme::on_accent())
                        } else {
                            rgb(theme::muted())
                        })
                        .when(active, |pill| pill.bg(rgb(theme::accent())))
                        .when(!active, |pill| {
                            pill.bg(rgb(theme::panel()))
                                .hover(|style| style.bg(rgba(theme::hover_strong())))
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.navigate_keep_page(mount.clone(), cx);
                            this.maybe_offer_elevation(cx);
                        }))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(letter))
                        .child(div().opacity(0.75).child(format!("{free} free")))
                }),
        )
    }

    /// The four-card summary strip under the header.
    fn kpi_strip(
        &mut self,
        scan: &ScanResult,
        diff: Option<(&str, i64)>,
        cx: &mut Context<Self>,
    ) -> Div {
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
                theme::folder_rose(),
                theme::on_folder_rose(),
            ),
            None => (
                "No baseline".to_string(),
                "Save a snapshot to compare".to_string(),
                theme::folder_rose(),
                theme::on_folder_rose(),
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
            format!("{} rules \u{b7} safe to clean", self.junk_stats.len())
        };
        div()
            .flex()
            .flex_wrap()
            .gap_3()
            .child(kpi_card(
                if scan.cached {
                    "Index read"
                } else {
                    "Scan time"
                },
                seconds_label(scan.elapsed),
                format!(
                    "{} files indexed{}",
                    scan.files,
                    match (scan.cached, scan.index_age) {
                        (true, Some(age)) => format!(" \u{b7} index {} old", age_label(age)),
                        (true, None) => " \u{b7} from index".to_string(),
                        (false, _) if scan.source_mft => " \u{b7} from the NTFS index".to_string(),
                        (false, _) => " \u{b7} folder walk".to_string(),
                    }
                ),
                theme::folder_periwinkle(),
                theme::on_folder_periwinkle(),
            ))
            .child(kpi_card(
                "Allocated space",
                allocated_value,
                allocated_detail,
                theme::folder_amber(),
                theme::on_folder_amber(),
            ))
            .child(kpi_card(
                "Snapshot diff",
                diff_value,
                diff_detail,
                diff_background,
                diff_foreground,
            ))
            .child(
                div()
                    .id("kpi-junk")
                    .rounded(px(theme::RADIUS_LG))
                    .cursor_pointer()
                    .hover(|style| style.opacity(0.9))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.open_junk_cleaner(cx);
                    }))
                    .child(kpi_card(
                        "Junk presets",
                        junk_value,
                        junk_detail,
                        theme::folder_mint(),
                        theme::on_folder_mint(),
                    )),
            )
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
                    rgb(theme::on_accent())
                } else {
                    rgb(theme::muted())
                })
                .when(view == current, |tab| tab.bg(rgb(theme::accent())))
                .when(view != current, |tab| {
                    tab.hover(|style| style.bg(rgba(theme::hover())))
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
            .bg(rgb(theme::panel()))
            .flex()
            .items_center()
            .gap_1()
            .child(pill(0, "Treemap", AnalyzerView::Treemap, current, cx))
            .child(pill(1, "Sunburst", AnalyzerView::Sunburst, current, cx))
            .child(pill(2, "Largest files", AnalyzerView::Largest, current, cx))
    }

    fn folder_tree(&mut self, scan: &ScanResult, cx: &mut Context<Self>) -> Div {
        let total = scan.total.max(1);
        let sort = self.tree_sort;
        let desc = self.tree_sort_desc;
        let filter = self.tree_filter.trim().to_lowercase();
        let filtering = !filter.is_empty();
        let rows = if filtering {
            filtered_tree_rows(&scan.root, &filter, sort, desc)
        } else {
            let mut rows = Vec::new();
            push_tree_rows(&scan.root, 0, &self.tree_expanded, sort, desc, &mut rows);
            if rows.len() >= TREE_ROW_CAP {
                rows.push(TreeRow::Note {
                    depth: 0,
                    text: "Tree stopped here - filter to narrow it".to_string(),
                });
            }
            rows
        };

        let filter_field = self.tree_filter_field(cx);
        let (page, page_count, start, end) = page_bounds(rows.len(), self.tree_page, TREE_PAGE);
        self.tree_page = page;
        let header = div()
            .flex()
            .items_center()
            .gap_1p5()
            .h(px(22.))
            .px_2()
            .border_b_1()
            .border_color(rgba(theme::border_soft()))
            .child(div().w(px(TREE_TOGGLE)).flex_none())
            .child(div().w(px(14.)).flex_none())
            .child(self.tree_column_header(
                "tree-head-folder",
                "FOLDER",
                None,
                Some(TreeSort::Name),
                sort,
                desc,
                cx,
            ))
            .child(self.tree_column_header(
                "tree-head-percent",
                "%",
                Some(COL_PERCENT),
                None,
                sort,
                desc,
                cx,
            ))
            .child(self.tree_column_header(
                "tree-head-size",
                "SIZE",
                Some(COL_SIZE),
                Some(TreeSort::Size),
                sort,
                desc,
                cx,
            ))
            .child(self.tree_column_header(
                "tree-head-allocated",
                "ALLOCATED",
                Some(COL_ALLOCATED),
                Some(TreeSort::Allocated),
                sort,
                desc,
                cx,
            ))
            .child(self.tree_column_header(
                "tree-head-items",
                "ITEMS",
                Some(COL_ITEMS),
                Some(TreeSort::Items),
                sort,
                desc,
                cx,
            ))
            .child(self.tree_column_header(
                "tree-head-files",
                "FILES",
                Some(COL_FILES),
                Some(TreeSort::Files),
                sort,
                desc,
                cx,
            ))
            .child(self.tree_column_header(
                "tree-head-folders",
                "FOLDERS",
                Some(COL_FOLDERS),
                Some(TreeSort::Folders),
                sort,
                desc,
                cx,
            ))
            .child(self.tree_column_header(
                "tree-head-modified",
                "MODIFIED",
                Some(COL_MODIFIED),
                Some(TreeSort::Modified),
                sort,
                desc,
                cx,
            ));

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
                    .gap_2()
                    .pl_2()
                    .child(
                        div()
                            .text_size(px(theme::FONT_LABEL))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::faint()))
                            .child("FOLDERS"),
                    )
                    .child(filter_field),
            )
            .child(header);

        if rows.is_empty() {
            card = card.child(
                div()
                    .px_2()
                    .py_3()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::faint()))
                    .child(if filtering {
                        "No folder matches the filter."
                    } else {
                        "No subfolders here."
                    }),
            );
        }

        for (offset, row) in rows[start..end].iter().enumerate() {
            let index = start + offset;
            card = card.child(match row {
                TreeRow::Folder {
                    node,
                    depth,
                    expanded,
                    has_children,
                } => {
                    let open_path = node.path.clone();
                    let menu_path = node.path.clone();
                    let toggle_path = node.path.clone();
                    let percent = node.size as f32 / total as f32;
                    let items = if node.omitted > 0 {
                        format!("{}+", node.children.len())
                    } else {
                        node.children.len().to_string()
                    };
                    let allocated = if node.allocated > 0 {
                        format_bytes(node.allocated)
                    } else {
                        "\u{2013}".to_string()
                    };
                    let modified = if node.modified > 0 {
                        format_date(Some(node.modified.saturating_mul(1000)))
                    } else {
                        "\u{2013}".to_string()
                    };
                    let toggle = if *has_children {
                        div()
                            .id(("analyzer-tree-toggle", index))
                            .size(px(TREE_TOGGLE))
                            .flex_none()
                            .rounded(px(4.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(!filtering, |button| {
                                button
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgba(theme::hover_strong())))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        if this.just_activated() {
                                            return;
                                        }
                                        if !this.tree_expanded.remove(&toggle_path) {
                                            this.tree_expanded.insert(toggle_path.clone());
                                        }
                                        cx.notify();
                                        cx.stop_propagation();
                                    }))
                            })
                            .child(icons::icon(
                                if *expanded {
                                    icons::CHEVRON_DOWN
                                } else {
                                    icons::CHEVRON_RIGHT
                                },
                                10.,
                                theme::muted(),
                            ))
                            .into_any_element()
                    } else {
                        div().size(px(TREE_TOGGLE)).flex_none().into_any_element()
                    };
                    div()
                        .id(("analyzer-tree-row", index))
                        .h(px(30.))
                        .pl(px(8. + *depth as f32 * TREE_INDENT))
                        .pr_2()
                        .rounded(px(theme::RADIUS_XS))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgba(theme::hover())))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            // A click that started on the admin offer must not
                            // finish on a row that moved under the pointer.
                            if this.elevated_read || this.just_activated() {
                                return;
                            }
                            this.scan_open = false;
                            this.navigate(open_path.clone(), cx);
                            this.set_page(AppPage::Explorer, cx);
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                                this.show_menu_for(menu_path.clone(), event, cx);
                                cx.stop_propagation();
                            }),
                        )
                        .child(toggle)
                        .child(icons::icon(
                            if *expanded {
                                icons::FOLDER_OPEN
                            } else {
                                icons::FOLDER
                            },
                            14.,
                            theme::amber(),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(theme::FONT_UI))
                                .text_color(rgb(theme::text_soft()))
                                .child(node.name.clone()),
                        )
                        .child(tree_cell(COL_PERCENT, format!("{:.1}%", percent * 100.)))
                        .child(tree_cell(COL_SIZE, format_bytes(node.size)))
                        .child(tree_cell(COL_ALLOCATED, allocated))
                        .child(tree_cell(COL_ITEMS, items))
                        .child(tree_cell(COL_FILES, node.files.to_string()))
                        .child(tree_cell(COL_FOLDERS, node.dirs.to_string()))
                        .child(tree_cell(COL_MODIFIED, modified))
                        .into_any_element()
                }
                TreeRow::Note { depth, text } => div()
                    .pl(px(8.
                        + *depth as f32 * TREE_INDENT
                        + TREE_TOGGLE
                        + 6.
                        + 14.
                        + 6.))
                    .py_1()
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::faint()))
                    .italic()
                    .child(text.clone())
                    .into_any_element(),
            });
        }
        if page_count > 1 {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .pt_1()
                    .border_t_1()
                    .border_color(rgba(theme::border_soft()))
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::faint()))
                    .child(self.tree_pager("tree-prev", "\u{2039} Prev", page > 0, -1, cx))
                    .child(format!("{} / {}", page + 1, page_count))
                    .child(self.tree_pager(
                        "tree-next",
                        "Next \u{203a}",
                        page + 1 < page_count,
                        1,
                        cx,
                    ))
                    .child(div().flex_1())
                    .child(format!(
                        "{} rows \u{b7} the treemap keeps everything",
                        rows.len()
                    )),
            );
        }
        card
    }

    fn tree_pager(
        &mut self,
        id: &'static str,
        label: &'static str,
        enabled: bool,
        delta: isize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(22.))
            .px_2()
            .rounded(px(theme::RADIUS_XS))
            .flex()
            .items_center()
            .text_size(px(theme::FONT_TINY))
            .text_color(rgb(if enabled {
                theme::accent_soft()
            } else {
                theme::faint()
            }))
            .when(enabled, |button| {
                button
                    .cursor_pointer()
                    .hover(|style| style.bg(rgba(theme::hover())))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if delta < 0 {
                            this.tree_page = this.tree_page.saturating_sub((-delta) as usize);
                        } else {
                            this.tree_page = this.tree_page.saturating_add(delta as usize);
                        }
                        cx.notify();
                    }))
            })
            .child(label)
    }

    /// Click an extension to see only its files; click it again (or the x) to
    /// clear. The file list switches to Largest so the result is visible.
    fn filter_by_extension(&mut self, extension: String, cx: &mut Context<Self>) {
        if extension.is_empty() || self.analyzer_ext_filter.as_deref() == Some(extension.as_str()) {
            self.analyzer_ext_filter = None;
            self.analyzer_ext_files.clear();
        } else {
            let files = self
                .scan
                .as_ref()
                .map(|scan| collect_extension_files(&scan.root, &extension, 300))
                .unwrap_or_default();
            self.analyzer_ext_files = files;
            self.analyzer_ext_filter = Some(extension);
            self.analyzer_view = AnalyzerView::Largest;
        }
        cx.notify();
    }

    fn treemap_drill(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        self.treemap_root = path;
        self.treemap_focus = None;
        cx.notify();
    }

    fn treemap_chip(
        &mut self,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self) + 'static,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(22.))
            .px_2()
            .rounded(px(theme::RADIUS_XS))
            .border_1()
            .border_color(rgba(theme::border()))
            .flex()
            .items_center()
            .text_size(px(theme::FONT_TINY))
            .text_color(rgb(theme::muted()))
            .cursor_pointer()
            .hover(|style| style.bg(rgba(theme::hover())))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                on_click(this);
                cx.notify();
            }))
            .child(label)
    }

    /// The treemap always draws the whole tree under the current drill root;
    /// a click on a folder drills in, a click on a file shows its path.
    fn treemap_panel(&mut self, scan: &ScanResult, cx: &mut Context<Self>) -> Div {
        let root = self
            .treemap_root
            .as_deref()
            .and_then(|path| node_at(&scan.root, path))
            .unwrap_or(&scan.root);
        let relative = root
            .path
            .strip_prefix(&scan.root.path)
            .map(|rest| rest.trim_start_matches(['\\', '/']).to_string())
            .unwrap_or_default();
        let up_target = std::path::Path::new(&root.path)
            .parent()
            .map(|parent| parent.to_string_lossy().to_string())
            .filter(|parent| !same_path(parent, &scan.root.path));
        let mut header = div()
            .flex()
            .items_center()
            .gap_2()
            .child(ui::section_label("TREEMAP"))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::muted()))
                    .child(if relative.is_empty() {
                        format!("{} - click a folder to drill in", scan.root.path)
                    } else {
                        relative
                    }),
            )
            .child(div().flex_1());
        if self.treemap_root.is_some() {
            if let Some(up_target) = up_target {
                header = header.child(self.treemap_chip("tm-up", "Up", cx, move |this| {
                    this.treemap_root = Some(up_target.clone());
                    this.treemap_focus = None;
                }));
            }
            header = header.child(self.treemap_chip("tm-all", "All", cx, |this| {
                this.treemap_root = None;
                this.treemap_focus = None;
            }));
        }
        let cells = treemap_layout(root, TREEMAP_WIDTH, TREEMAP_HEIGHT);
        let mut panel = div()
            .w_full()
            .rounded(px(theme::RADIUS_LG))
            .bg(rgb(theme::panel()))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(header)
            .child(self.treemap_mosaic(cells, cx));
        if let Some(node) = self
            .treemap_focus
            .as_deref()
            .and_then(|path| node_at(&scan.root, path))
        {
            let path = node.path.clone();
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::text_soft()))
                    .child(icons::icon(icons::FILE, 13., theme::slate()))
                    .child(div().min_w_0().truncate().child(node.path.clone()))
                    .child(format_bytes(node.size))
                    .child(div().flex_1())
                    .child(
                        ui::pill_button("tm-reveal", "Reveal", icons::FOLDER_OPEN).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                // Keep the analyzer tab as it is; the file
                                // shows up in its own tab.
                                this.reveal_in_new_tab(path.clone(), cx);
                            }),
                        ),
                    ),
            );
        }
        panel
    }

    fn treemap_mosaic(&mut self, cells: Vec<TreemapCell>, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut mosaic = div()
            .id("tm-mosaic")
            .relative()
            .w_full()
            .h(px(TREEMAP_HEIGHT))
            .rounded(px(theme::RADIUS_SM))
            .overflow_hidden()
            .bg(rgb(theme::panel()));
        for (index, cell) in cells.into_iter().enumerate() {
            let path = cell.path;
            let is_dir = cell.is_dir;
            let name = cell.name;
            let size = cell.size;
            let mut tile = div()
                .id(("tm-cell", index))
                .absolute()
                .left(relative(cell.x / TREEMAP_WIDTH))
                .top(relative(cell.y / TREEMAP_HEIGHT))
                .w(relative(cell.w / TREEMAP_WIDTH))
                .h(relative(cell.h / TREEMAP_HEIGHT))
                .overflow_hidden()
                .bg(rgb(cell.color))
                .border_1()
                .border_color(rgba((theme::text() << 8) | 0x24))
                .p_0p5()
                .cursor_pointer()
                .hover(|style| style.border_color(rgba(theme::accent())))
                .tooltip(ui::tooltip(format!("{name} \u{b7} {}", format_bytes(size))))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if is_dir {
                        this.treemap_drill(Some(path.clone()), cx);
                    } else {
                        this.treemap_focus = Some(path.clone());
                        cx.notify();
                    }
                    cx.stop_propagation();
                }));
            if cell.w > 72. {
                tile = tile.child(
                    div()
                        .truncate()
                        .text_size(px(theme::FONT_TINY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::text()))
                        .child(name),
                );
            }
            if cell.w > 90. && cell.h > 42. {
                tile = tile.child(
                    div()
                        .truncate()
                        .text_size(px(9.))
                        .text_color(rgb(theme::muted()))
                        .child(format_bytes(size)),
                );
            }
            mosaic = mosaic.child(tile);
        }
        mosaic
    }

    fn tree_filter_field(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let editing = self.tree_filter_editing;
        let query = self.tree_filter.clone();
        let empty = query.is_empty();
        div()
            .id("tree-filter-field")
            .h(px(26.))
            .w(px(220.))
            .px_2()
            .rounded_full()
            .border_1()
            .border_color(rgba(if editing {
                theme::accent()
            } else {
                theme::border()
            }))
            .bg(rgb(theme::raised()))
            .flex()
            .items_center()
            .gap_1p5()
            .cursor_text()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.tree_filter_editing = true;
                cx.notify();
            }))
            .child(icons::icon(icons::SEARCH, 12., theme::faint()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(if empty { theme::faint() } else { theme::text() }))
                    .child(if empty {
                        "Filter folders".to_string()
                    } else {
                        query
                    }),
            )
            .when(editing, |field| {
                field.child(
                    div()
                        .w(px(1.))
                        .h(px(12.))
                        .flex_none()
                        .bg(rgb(theme::accent())),
                )
            })
            .when(!empty, |field| {
                field.child(
                    div()
                        .id("tree-filter-clear")
                        .size(px(14.))
                        .flex_none()
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgba(theme::hover_strong())))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.tree_filter.clear();
                            cx.notify();
                        }))
                        .child(icons::icon(icons::X, 9., theme::muted())),
                )
            })
    }

    fn tree_column_header(
        &mut self,
        id: &'static str,
        label: &'static str,
        width: Option<f32>,
        column: Option<TreeSort>,
        sort: TreeSort,
        desc: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = column == Some(sort);
        let mut cell = div()
            .id(id)
            .h_full()
            .flex()
            .flex_none()
            .items_center()
            .gap_0p5()
            .text_size(px(theme::FONT_TINY))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(if active {
                theme::accent_soft()
            } else {
                theme::faint()
            }));
        cell = match width {
            Some(width) => cell.w(px(width)).justify_end(),
            None => cell.flex_1().min_w_0(),
        };
        cell = cell.child(label);
        if active {
            cell = cell.child(icons::icon(
                if desc {
                    icons::CHEVRON_DOWN
                } else {
                    icons::CHEVRON_UP
                },
                9.,
                theme::accent_soft(),
            ));
        }
        if let Some(column) = column {
            cell = cell
                .cursor_pointer()
                .hover(|style| style.text_color(rgb(theme::muted())))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if this.tree_sort == column {
                        this.tree_sort_desc = !this.tree_sort_desc;
                    } else {
                        this.tree_sort = column;
                        this.tree_sort_desc = column != TreeSort::Name;
                    }
                    this.tree_page = 0;
                    cx.notify();
                }));
        }
        cell
    }
}

// ---------------------------------------------------------------------------
// Folder tree rows
// ---------------------------------------------------------------------------

/// One visible line of the analyzer's folder tree.
enum TreeRow<'a> {
    Folder {
        node: &'a ScanNode,
        depth: usize,
        expanded: bool,
        has_children: bool,
    },
    /// A muted line explaining folders that exist but are not rendered.
    Note { depth: usize, text: String },
}

fn tree_cell(width: f32, value: String) -> Div {
    div()
        .w(px(width))
        .flex_none()
        .text_right()
        .font_features(ui::tnum())
        .text_size(px(theme::FONT_TINY))
        .text_color(rgb(theme::muted()))
        .child(value)
}

fn folder_children(node: &ScanNode) -> usize {
    node.children.iter().filter(|child| child.is_dir).count()
}

/// Folder children in display order. Sorting is per folder, so the tree keeps
/// its shape while the values inside each level move.
fn sorted_folders<'a>(node: &'a ScanNode, sort: TreeSort, desc: bool) -> Vec<&'a ScanNode> {
    let mut folders: Vec<&ScanNode> = node.children.iter().filter(|child| child.is_dir).collect();
    match sort {
        TreeSort::Name => folders.sort_by_cached_key(|folder| folder.name.to_lowercase()),
        TreeSort::Size => folders.sort_by_key(|folder| folder.size),
        TreeSort::Allocated => folders.sort_by_key(|folder| folder.allocated),
        TreeSort::Items => folders.sort_by_key(|folder| folder.children.len() + folder.omitted),
        TreeSort::Files => folders.sort_by_key(|folder| folder.files),
        TreeSort::Folders => folders.sort_by_key(|folder| folder.dirs),
        TreeSort::Modified => folders.sort_by_key(|folder| folder.modified),
    }
    if desc {
        folders.reverse();
    }
    folders
}

/// Flatten the expanded part of the tree into rows. Nothing under a collapsed
/// folder is touched, which is what keeps a drive-sized tree cheap.
fn push_tree_rows<'a>(
    parent: &'a ScanNode,
    depth: usize,
    expanded: &HashSet<String>,
    sort: TreeSort,
    desc: bool,
    rows: &mut Vec<TreeRow<'a>>,
) {
    let folders = sorted_folders(parent, sort, desc);
    let shown = folders.len().min(TREE_CHILD_CAP);
    for folder in folders.iter().take(shown).copied() {
        if rows.len() >= TREE_ROW_CAP {
            return;
        }
        let open = expanded.contains(folder.path.as_str());
        let has_children = folder_children(folder) > 0;
        rows.push(TreeRow::Folder {
            node: folder,
            depth,
            expanded: open,
            has_children,
        });
        if open {
            push_tree_rows(folder, depth + 1, expanded, sort, desc, rows);
        }
    }
    if shown < folders.len() {
        rows.push(TreeRow::Note {
            depth,
            text: format!("{} more folders not shown", folders.len() - shown),
        });
    }
    if parent.omitted > 0 {
        rows.push(TreeRow::Note {
            depth,
            text: format!("{} items dropped by the scan", parent.omitted),
        });
    }
}

/// The matching part of the tree, kept as a small tree so ancestors can be
/// rendered above their matches.
struct FilteredFolder<'a> {
    node: &'a ScanNode,
    children: Vec<FilteredFolder<'a>>,
}

fn filter_folders<'a>(
    node: &'a ScanNode,
    needle: &str,
    budget: &mut usize,
    visited: &mut usize,
) -> Option<FilteredFolder<'a>> {
    if *budget == 0 || *visited >= TREE_FILTER_VISIT_CAP {
        return None;
    }
    *visited += 1;
    let self_match = node.name.to_lowercase().contains(needle);
    let mut children = Vec::new();
    for child in &node.children {
        if !child.is_dir {
            continue;
        }
        if *budget == 0 || *visited >= TREE_FILTER_VISIT_CAP {
            break;
        }
        if let Some(filtered) = filter_folders(child, needle, budget, visited) {
            children.push(filtered);
        }
    }
    if self_match || !children.is_empty() {
        *budget -= 1;
        Some(FilteredFolder { node, children })
    } else {
        None
    }
}

fn filtered_tree_rows<'a>(
    root: &'a ScanNode,
    needle: &str,
    sort: TreeSort,
    desc: bool,
) -> Vec<TreeRow<'a>> {
    let mut rows = Vec::new();
    let mut budget = TREE_ROW_CAP;
    let mut visited = 0usize;
    let mut roots = Vec::new();
    for child in sorted_folders(root, sort, desc) {
        if budget == 0 || visited >= TREE_FILTER_VISIT_CAP {
            break;
        }
        if let Some(filtered) = filter_folders(child, needle, &mut budget, &mut visited) {
            roots.push(filtered);
        }
    }
    for root in &roots {
        push_filtered_rows(root, 0, sort, desc, &mut rows);
    }
    if visited >= TREE_FILTER_VISIT_CAP || budget == 0 {
        rows.push(TreeRow::Note {
            depth: 0,
            text: "Search stopped early - refine the filter".to_string(),
        });
    }
    rows
}

fn push_filtered_rows<'a>(
    folder: &FilteredFolder<'a>,
    depth: usize,
    sort: TreeSort,
    desc: bool,
    rows: &mut Vec<TreeRow<'a>>,
) {
    if rows.len() >= TREE_ROW_CAP {
        return;
    }
    let has_children = !folder.children.is_empty();
    rows.push(TreeRow::Folder {
        node: folder.node,
        depth,
        expanded: has_children,
        has_children,
    });
    let mut children: Vec<&FilteredFolder<'a>> = folder.children.iter().collect();
    match sort {
        TreeSort::Name => children.sort_by_cached_key(|child| child.node.name.to_lowercase()),
        TreeSort::Size => children.sort_by_key(|child| child.node.size),
        TreeSort::Allocated => children.sort_by_key(|child| child.node.allocated),
        TreeSort::Items => {
            children.sort_by_key(|child| child.node.children.len() + child.node.omitted)
        }
        TreeSort::Files => children.sort_by_key(|child| child.node.files),
        TreeSort::Folders => children.sort_by_key(|child| child.node.dirs),
        TreeSort::Modified => children.sort_by_key(|child| child.node.modified),
    }
    if desc {
        children.reverse();
    }
    let shown = children.len().min(TREE_CHILD_CAP);
    for child in children.iter().take(shown) {
        push_filtered_rows(child, depth + 1, sort, desc, rows);
    }
    if shown < children.len() {
        rows.push(TreeRow::Note {
            depth: depth + 1,
            text: format!("{} more folders not shown", children.len() - shown),
        });
    }
}

fn extension_card(scan: &ScanResult, active: Option<&str>, cx: &mut Context<ExplorerApp>) -> Div {
    let mut card = div()
        .rounded(px(theme::RADIUS_LG))
        .bg(rgb(theme::panel()))
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .child(ui::section_label("BY EXTENSION"));
    if let Some(active) = active {
        card = card.child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::accent_soft()))
                .child(format!(".{active} files only"))
                .child(
                    div()
                        .id("ext-filter-clear")
                        .px_1()
                        .rounded(px(theme::RADIUS_XS))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgba(theme::hover())))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.filter_by_extension(String::new(), cx);
                        }))
                        .child("\u{00d7}"),
                ),
        );
    }
    if scan.extensions.is_empty() {
        card = card.child(
            div()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::faint()))
                .child("No files scanned."),
        );
    }
    for (index, stat) in scan.extensions.iter().take(8).enumerate() {
        let color = palette()[index % palette().len()];
        let ink = palette_ink()[index % palette_ink().len()];
        let extension = stat.extension.clone();
        let is_active = active == Some(stat.extension.as_str());
        card = card.child(
            div()
                .id(("ext-filter", index))
                .px_1()
                .py_0p5()
                .rounded(px(theme::RADIUS_XS))
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .when(is_active, |row| row.bg(rgba(theme::selected())))
                .when(!is_active, |row| {
                    row.hover(|style| style.bg(rgba(theme::hover())))
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.filter_by_extension(extension.clone(), cx);
                }))
                .child(
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(rgb(color))
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(ink))
                        .child(format!(".{}", stat.extension)),
                )
                .child(
                    div()
                        .flex_1()
                        .text_right()
                        .font_features(ui::tnum())
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::muted()))
                        .child(format_bytes(stat.size)),
                ),
        );
    }
    card
}

/// Clamp a page index and return `(page, pages, start, end)` for a list.
fn page_bounds(total: usize, page: usize, size: usize) -> (usize, usize, usize, usize) {
    let size = size.max(1);
    let pages = total.div_ceil(size).max(1);
    let page = page.min(pages - 1);
    let start = (page * size).min(total);
    let end = (start + size).min(total);
    (page, pages, start, end)
}

/// Where the sidebar's Disk Analyzer entry should land: the analyzer's own
/// last folder, unless the analyzer is already the open page or the folder is
/// the one already shown.
fn analyzer_entry_path(page: AppPage, remembered: Option<&str>, current: &str) -> Option<String> {
    if page == AppPage::DiskAnalyzer {
        return None;
    }
    remembered
        .filter(|path| !same_path(path, current))
        .map(str::to_string)
}

fn node_at<'a>(root: &'a ScanNode, path: &str) -> Option<&'a ScanNode> {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if node.path.eq_ignore_ascii_case(path) {
            return Some(node);
        }
        stack.extend(node.children.iter());
    }
    None
}

/// Every file with this extension in the tree, largest first.
fn collect_extension_files(
    root: &ScanNode,
    extension: &str,
    limit: usize,
) -> Vec<dfe_vfs::FileStat> {
    let mut files = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if node.is_dir {
            stack.extend(node.children.iter());
        } else {
            let matches = std::path::Path::new(&node.name)
                .extension()
                .map(|candidate| candidate.eq_ignore_ascii_case(extension))
                .unwrap_or(false);
            if matches {
                files.push(dfe_vfs::FileStat {
                    name: node.name.clone(),
                    path: node.path.clone(),
                    size: node.size,
                    modified: node.modified,
                });
            }
        }
    }
    files.sort_by(|a, b| b.size.cmp(&a.size));
    files.truncate(limit);
    files
}

/// The logical size the treemap is laid out in; rendering uses fractions of
/// this, so the mosaic fills whatever the panel really measures.
const TREEMAP_WIDTH: f32 = 1000.;
const TREEMAP_HEIGHT: f32 = 340.;

/// One cell of the flat treemap mosaic.
struct TreemapCell {
    path: String,
    name: String,
    size: u64,
    is_dir: bool,
    color: u32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// Lay the whole tree out as nested squarified mosaics and flatten it into one
/// paint order: a folder first, its children on top of it.
fn treemap_layout(root: &ScanNode, width: f32, height: f32) -> Vec<TreemapCell> {
    const BUDGET: usize = 420;
    let mut cells = Vec::new();
    let mut queue = std::collections::VecDeque::new();
    queue.push_back((root, (0.0f32, 0.0f32, width, height), 0usize, 0usize));
    while let Some((node, rect, depth, seed)) = queue.pop_front() {
        if cells.len() >= BUDGET || rect.2 < 5. || rect.3 < 5. {
            continue;
        }
        let children: Vec<&ScanNode> = node
            .children
            .iter()
            .filter(|child| child.size > 0)
            .collect();
        if children.is_empty() {
            continue;
        }
        let sizes: Vec<u64> = children.iter().map(|child| child.size).collect();
        for item in dfe_core::treemap::squarify(&sizes, rect.2, rect.3) {
            if cells.len() >= BUDGET {
                break;
            }
            let child = children[item.index];
            let cell = (rect.0 + item.x, rect.1 + item.y, item.w, item.h);
            let branch = if depth == 0 { item.index } else { seed };
            let subdivide = child.is_dir && depth < 8 && cell.2 > 22. && cell.3 > 16.;
            cells.push(TreemapCell {
                path: child.path.clone(),
                name: child.name.clone(),
                size: child.size,
                is_dir: child.is_dir,
                color: shade(palette()[branch % palette().len()], depth),
                x: cell.0,
                y: cell.1,
                w: cell.2,
                h: cell.3,
            });
            if subdivide {
                queue.push_back((child, cell, depth + 1, branch));
            }
        }
    }
    cells
}

/// Darken a pastel by nesting depth so every level stays readable.
fn shade(color: u32, depth: usize) -> u32 {
    let amount = (depth as f32 * 0.05).min(0.35);
    let channel = |shift: u32| -> u32 {
        let value = ((color >> shift) & 0xff) as f32;
        (value * (1.0 - amount)).round() as u32
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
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
                palette()[index % palette().len()],
            )
        })
        .collect();

    div()
        .h(px(260.))
        .w_full()
        .rounded(px(theme::RADIUS_LG))
        .bg(rgb(theme::panel()))
        .p_3()
        .flex()
        .gap_4()
        .child(
            div().w(px(240.)).h_full().flex_none().child(
                canvas(
                    move |_bounds, _window, _cx| segments,
                    |bounds, segments, window, _cx| {
                        let center_x =
                            f32::from(bounds.origin.x) + f32::from(bounds.size.width) / 2.0;
                        let center_y =
                            f32::from(bounds.origin.y) + f32::from(bounds.size.height) / 2.0;
                        let radius =
                            f32::from(bounds.size.width).min(f32::from(bounds.size.height)) / 2.0;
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
                                .text_color(rgb(theme::text_soft()))
                                .child(name),
                        )
                        .child(
                            div()
                                .font_features(ui::tnum())
                                .text_size(px(theme::FONT_META))
                                .text_color(rgb(theme::muted()))
                                .child(format_bytes(size)),
                        )
                })),
        )
}

fn largest_panel(
    scan: &ScanResult,
    extension: Option<&str>,
    extension_files: &[dfe_vfs::FileStat],
    cx: &mut Context<ExplorerApp>,
) -> Div {
    let files: Vec<&dfe_vfs::FileStat> = match extension {
        Some(_) => extension_files.iter().collect(),
        None => scan.largest_files.iter().collect(),
    };
    let shown = if extension.is_some() { 100 } else { 10 };
    let max = files.first().map(|file| file.size).unwrap_or(1).max(1);
    let mut panel = div()
        .rounded(px(theme::RADIUS_LG))
        .bg(rgb(theme::panel()))
        .p_3()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(ui::section_label("LARGEST FILES"))
                .when_some(extension, |heading, extension| {
                    heading.child(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .bg(rgba(theme::accent_wash()))
                            .font_family(theme::MONO_FONT)
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::accent_soft()))
                            .child(format!(".{extension}")),
                    )
                }),
        );
    if files.is_empty() {
        panel = panel.child(
            div()
                .py_2()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::faint()))
                .child(if extension.is_some() {
                    "No files with this extension."
                } else {
                    "No files scanned."
                }),
        );
    }
    for (index, file) in files.iter().take(shown).enumerate() {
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
                .hover(|style| style.bg(rgba(theme::hover())))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                        this.show_menu_for(menu_path.clone(), event, cx);
                        cx.stop_propagation();
                    }),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    if this.elevated_read || this.just_activated() {
                        return;
                    }
                    let parent = std::path::Path::new(&path)
                        .parent()
                        .map(|parent| parent.to_string_lossy().to_string())
                        .unwrap_or_else(|| path.clone());
                    this.navigate(parent, cx);
                    this.pane_mut().selection = vec![path.clone()];
                    this.pane_mut().anchor = None;
                    this.set_page(AppPage::Explorer, cx);
                    cx.notify();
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
        spans.push((&scan.root, total - covered));
    }
    let span_total: f32 = spans.iter().map(|(_, size)| *size).sum();

    for (index, (node, size)) in spans.iter().enumerate() {
        let sweep = std::f32::consts::TAU * (size / span_total);
        let color = palette()[index % palette().len()];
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
                let child_sweep = sweep * (child.size as f32 / parent_total).min(1.0);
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

fn ring_points(
    center_x: f32,
    center_y: f32,
    radius: f32,
    segment: &RingSegment,
) -> Vec<gpui::Point<gpui::Pixels>> {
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

fn changes_card(age: &str, deltas: &[FolderDelta]) -> Div {
    let mut card = div()
        .rounded(px(theme::RADIUS_LG))
        .bg(rgb(theme::panel()))
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .child(ui::section_label("CHANGES"))
        .child(
            div()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::faint()))
                .child(format!("against a snapshot from {age}")),
        );
    if deltas.is_empty() {
        card = card.child(
            div()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::faint()))
                .child("Nothing changed."),
        );
    }
    for (index, delta) in deltas.iter().take(8).enumerate() {
        let change = delta.delta();
        let color = if change > 0 {
            theme::rose()
        } else {
            theme::emerald()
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
                        .text_color(rgb(theme::text_soft()))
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
        .bg(rgb(theme::panel()))
        .p_3()
        .flex()
        .flex_col()
        .gap_1()
        .child(ui::section_label("UNREADABLE"))
        .child(
            div()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::faint()))
                .child(format!(
                    "{} folders could not be read (access denied). Run the app as administrator to include them.",
                    scan.skipped.len()
                )),
        )
        .children(scan.skipped.iter().take(5).map(|path| {
            div()
                .truncate()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::muted()))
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
                .text_color(rgb(theme::muted()))
                .child(title.to_string()),
        )
        .child(
            div()
                .max_w(px(420.))
                .truncate()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::faint()))
                .child(detail.to_string()),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use dfe_vfs::ScanNode;

    use crate::app::{AppPage, TreeSort};

    use super::{
        TREE_CHILD_CAP, TreeRow, age_label, analyzer_entry_path, filtered_tree_rows, page_bounds,
        push_tree_rows, seconds_label, shell_argument, sorted_folders,
    };

    fn file(name: &str, size: u64) -> ScanNode {
        ScanNode {
            name: name.to_string(),
            path: name.to_string(),
            size,
            allocated: 0,
            files: 1,
            dirs: 0,
            modified: 0,
            is_dir: false,
            children: Vec::new(),
            omitted: 0,
        }
    }

    fn folder(name: &str, size: u64, children: Vec<ScanNode>) -> ScanNode {
        let files = children.iter().filter(|child| !child.is_dir).count() as u64;
        let dirs = children
            .iter()
            .filter(|child| child.is_dir)
            .map(|child| 1 + child.dirs)
            .sum();
        ScanNode {
            name: name.to_string(),
            path: name.to_string(),
            size,
            allocated: 0,
            files,
            dirs,
            modified: 0,
            is_dir: true,
            children,
            omitted: 0,
        }
    }

    fn row_names(rows: &[TreeRow<'_>]) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                TreeRow::Folder { node, depth, .. } => {
                    format!("{}{}", "  ".repeat(*depth), node.name)
                }
                TreeRow::Note { text, .. } => text.clone(),
            })
            .collect()
    }

    #[test]
    fn the_sidebar_returns_to_the_analyzers_own_folder() {
        assert_eq!(
            analyzer_entry_path(AppPage::Explorer, Some(r"C:\Work"), r"D:\Other"),
            Some(r"C:\Work".to_string())
        );
        assert_eq!(
            analyzer_entry_path(AppPage::Explorer, Some(r"c:\work"), r"C:\Work"),
            None,
            "already there"
        );
        assert_eq!(
            analyzer_entry_path(AppPage::DiskAnalyzer, Some(r"C:\Work"), r"D:\Other"),
            None,
            "stay on the open page"
        );
        assert_eq!(
            analyzer_entry_path(AppPage::Dashboard, None, r"C:\"),
            None,
            "nothing remembered yet"
        );
    }

    #[test]
    fn pages_clamp_and_never_run_past_the_rows() {
        assert_eq!(page_bounds(0, 3, 30), (0, 1, 0, 0));
        assert_eq!(page_bounds(65, 0, 30), (0, 3, 0, 30));
        assert_eq!(page_bounds(65, 2, 30), (2, 3, 60, 65));
        assert_eq!(page_bounds(65, 9, 30), (2, 3, 60, 65));
        assert_eq!(page_bounds(30, 1, 30), (0, 1, 0, 30));
    }

    #[test]
    fn the_tree_sorts_one_folder_at_a_time() {
        let root = folder(
            "root",
            100,
            vec![
                folder("b", 10, vec![]),
                folder("a", 30, vec![]),
                folder("c", 20, vec![]),
            ],
        );
        let names = |sort, desc| {
            sorted_folders(&root, sort, desc)
                .iter()
                .map(|node| node.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(TreeSort::Size, true), ["a", "c", "b"]);
        assert_eq!(names(TreeSort::Size, false), ["b", "c", "a"]);
        assert_eq!(names(TreeSort::Name, false), ["a", "b", "c"]);
    }

    #[test]
    fn only_expanded_folders_reveal_their_children() {
        let root = folder(
            "root",
            100,
            vec![
                folder("a", 60, vec![folder("a1", 50, vec![])]),
                folder("b", 40, vec![]),
            ],
        );
        let rows = |expanded: &[&str]| {
            let set: HashSet<String> = expanded.iter().map(|name| name.to_string()).collect();
            let mut rows = Vec::new();
            push_tree_rows(&root, 0, &set, TreeSort::Size, true, &mut rows);
            row_names(&rows)
        };
        assert_eq!(rows(&[]), ["a", "b"]);
        assert_eq!(rows(&["a"]), ["a", "  a1", "b"]);
    }

    #[test]
    fn the_filter_keeps_matches_and_their_ancestors() {
        let root = folder(
            "root",
            100,
            vec![
                folder(
                    "docs",
                    40,
                    vec![folder("invoices", 30, vec![folder("2024", 20, vec![])])],
                ),
                folder("photos", 60, vec![folder("trip", 50, vec![])]),
            ],
        );
        let rows = filtered_tree_rows(&root, "2024", TreeSort::Size, true);
        assert_eq!(row_names(&rows), ["docs", "  invoices", "    2024"]);
    }

    #[test]
    fn a_folder_with_too_many_children_is_capped_and_says_so() {
        let children: Vec<ScanNode> = (0..TREE_CHILD_CAP + 5)
            .map(|index| folder(&format!("f{index:03}"), 1, vec![]))
            .collect();
        let root = folder("root", 1, children);
        let mut rows = Vec::new();
        push_tree_rows(&root, 0, &HashSet::new(), TreeSort::Name, false, &mut rows);
        assert_eq!(rows.len(), TREE_CHILD_CAP + 1);
        assert!(
            matches!(&rows[TREE_CHILD_CAP], TreeRow::Note { text, .. } if text.contains("5 more"))
        );
        // A file child is not a tree row.
        let mixed = folder("mixed", 2, vec![file("a.txt", 1), folder("sub", 1, vec![])]);
        let mut rows = Vec::new();
        push_tree_rows(&mixed, 0, &HashSet::new(), TreeSort::Name, false, &mut rows);
        assert_eq!(row_names(&rows), ["sub"]);
    }

    #[test]
    fn the_folder_tree_exports_as_csv() {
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
        assert_eq!(
            seconds_label(std::time::Duration::from_millis(482)),
            "482 ms"
        );
        assert_eq!(
            seconds_label(std::time::Duration::from_millis(2_100)),
            "2.10 s"
        );
        assert_eq!(age_label(45), "45 s");
        assert_eq!(age_label(720), "12 m");
        assert_eq!(age_label(9_000), "2 h");
        assert_eq!(age_label(180_000), "2 d");
    }
}
