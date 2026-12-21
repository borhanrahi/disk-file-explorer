//! Install with monitoring: snapshot the PC, launch an installer, record what
//! changed, and manage the saved install traces (export/import `.prunetraces`).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dfe_vfs::install_trace_file::MAX_TRACE_FILE_BYTES;
use dfe_vfs::{
    MonitorState, MonitorStatus, TraceFileError, TraceImportSummary, TraceSummary,
    build_trace_file, cancel_install_monitor, delete_trace, finish_install_monitor,
    import_trace_file, list_traces, monitor_status, start_install_monitor, trace_file_name,
    trace_installed_here, validate_installer,
};
use gpui::{
    Animation, AnimationExt, ClickEvent, Context, Div, ElementId, FontWeight, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, div, millis, prelude::*, px,
    relative, rgb, rgba,
};

use crate::app::{
    AppPage, ExplorerApp, InstallMonitorExportRequest, InstallMonitorPick,
};
use crate::icons;
use crate::{theme, ui};

const POLL_MS: u64 = 1500;
const EXPORT_FOLDER: &str = "install-traces-exports";

const INTRO: &str = "Choose an installer. RustEx records what is on this PC, runs the installer, then records again. Uninstalling that program later removes exactly what its installer added. Anything else changing on the PC meanwhile can end up in the record, so keep it quiet.";
const HINT: &str = "Export saves these records to a .prunetraces file. Import brings them back, on this PC or on another one with the same programs.";

impl ExplorerApp {
    pub(crate) fn open_install_monitor(&mut self, cx: &mut Context<Self>) {
        self.ensure_apps(cx);
        self.install_monitor_open = true;
        self.install_monitor_error = None;
        self.install_monitor_file_error = None;
        self.install_monitor_transferring = false;
        self.install_monitor_export_request = None;
        self.install_monitor_exported_path = None;
        self.install_monitor_traces = list_traces();
        let status = monitor_status();
        self.install_monitor_starting = status.state == MonitorState::Snapshotting;
        self.monitor_status = status;
        self.ensure_monitor_poll(cx);
        cx.notify();
    }

    pub(crate) fn close_install_monitor(&mut self, cx: &mut Context<Self>) {
        if self.install_monitor_starting {
            return;
        }
        self.install_monitor_open = false;
        self.install_monitor_poll_task = None;
        cx.notify();
    }

    pub(crate) fn start_monitored_install(&mut self, cx: &mut Context<Self>) {
        if self.install_monitor_starting || self.install_monitor_action_task.is_some() {
            return;
        }
        let path = self.install_monitor_installer.trim().to_string();
        if path.is_empty() {
            return;
        }
        if let Some(problem) = validate_installer(&path) {
            self.install_monitor_error = Some(format!("Couldn't start monitoring: {problem}"));
            cx.notify();
            return;
        }
        self.install_monitor_error = None;
        self.install_monitor_starting = true;
        self.install_monitor_action_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { start_install_monitor(&path) })
                .await;
            this.update(cx, |this, cx| {
                this.install_monitor_action_task = None;
                this.install_monitor_starting = false;
                match result {
                    Ok(status) => {
                        this.apply_monitor_status(status, cx);
                        this.ensure_monitor_poll(cx);
                    }
                    Err(error) => {
                        this.install_monitor_error =
                            Some(format!("Couldn't start monitoring: {error}"));
                        cx.notify();
                    }
                }
            })
            .ok();
        }));
        cx.notify();
    }

    pub(crate) fn pick_installer_path(&mut self, cx: &mut Context<Self>) {
        self.begin_install_monitor_pick(InstallMonitorPick::Installer, cx);
    }

    pub(crate) fn pick_import_traces(&mut self, cx: &mut Context<Self>) {
        self.begin_install_monitor_pick(InstallMonitorPick::Traces, cx);
    }

    fn begin_install_monitor_pick(&mut self, pick: InstallMonitorPick, cx: &mut Context<Self>) {
        if self.install_monitor_starting || self.install_monitor_action_task.is_some() {
            return;
        }
        let target_dir = if pick == InstallMonitorPick::ExportFolder {
            Some(self.export_start_dir())
        } else {
            None
        };
        self.begin_install_monitor_pick_at(pick, target_dir, cx);
    }

    fn begin_install_monitor_pick_at(
        &mut self,
        pick: InstallMonitorPick,
        target_dir: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.install_monitor_pick = Some(pick);
        self.install_monitor_open = false;
        self.install_monitor_error = None;
        self.install_monitor_file_error = None;
        self.clear_selection();
        let current = self.current_path();
        self.set_page(AppPage::Explorer, cx);
        if let Some(target) = target_dir.filter(|path| export_folder_ok(path)) {
            if !current.eq_ignore_ascii_case(&target) {
                self.navigate(target, cx);
            }
        } else if !export_folder_ok(&current) {
            let fallback = std::env::var("USERPROFILE")
                .ok()
                .filter(|path| std::path::Path::new(path).is_dir())
                .unwrap_or_else(|| "C:\\".to_string());
            self.navigate(fallback, cx);
        }
        cx.notify();
    }

    fn export_start_dir(&self) -> String {
        if let Some(dir) = self.install_monitor_export_dir.as_deref()
            && std::path::Path::new(dir).is_dir()
        {
            return dir.to_string();
        }
        if let Some(data) = dfe_vfs::data_dir() {
            let dir = data.join(EXPORT_FOLDER);
            if std::fs::create_dir_all(&dir).is_ok() {
                return dir.to_string_lossy().to_string();
            }
        }
        if let Ok(home) = std::env::var("USERPROFILE") {
            let documents = std::path::Path::new(&home).join("Documents");
            if documents.is_dir() {
                return documents.to_string_lossy().to_string();
            }
            if std::path::Path::new(&home).is_dir() {
                return home;
            }
        }
        "C:\\".to_string()
    }

    pub(crate) fn install_monitor_pick_accepts(&self, path: &str) -> bool {
        let Some(pick) = self.install_monitor_pick else {
            return false;
        };
        install_pick_path_ok(pick, path)
    }

    pub(crate) fn confirm_install_monitor_pick(&mut self, cx: &mut Context<Self>) {
        let Some(pick) = self.install_monitor_pick else {
            return;
        };
        if pick == InstallMonitorPick::ExportFolder {
            let dir = self.current_path();
            if export_folder_ok(&dir) {
                self.finish_export_monitor_traces(dir, cx);
            }
            return;
        }
        let selection = self.pane().selection.clone();
        if selection.len() != 1 {
            return;
        }
        let path = selection[0].clone();
        if !install_pick_path_ok(pick, &path) {
            return;
        }
        self.confirm_install_monitor_pick_with(path, cx);
    }

    pub(crate) fn confirm_install_monitor_pick_with(
        &mut self,
        path: String,
        cx: &mut Context<Self>,
    ) {
        let Some(pick) = self.install_monitor_pick else {
            return;
        };
        if !install_pick_path_ok(pick, &path) {
            return;
        }
        self.install_monitor_pick = None;
        self.install_monitor_open = true;
        self.set_page(AppPage::Uninstaller, cx);
        match pick {
            InstallMonitorPick::Installer => {
                self.install_monitor_installer = path;
                self.install_monitor_error = None;
            }
            InstallMonitorPick::Traces => {
                self.import_traces_from_path(path, cx);
            }
            InstallMonitorPick::ExportFolder => {}
        }
        cx.notify();
    }

    pub(crate) fn cancel_install_monitor_pick(&mut self, cx: &mut Context<Self>) {
        if self.install_monitor_pick.take().is_none() {
            return;
        }
        self.install_monitor_export_request = None;
        self.set_page(AppPage::Uninstaller, cx);
        self.install_monitor_open = true;
        cx.notify();
    }

    fn finish_export_monitor_traces(&mut self, dir: String, cx: &mut Context<Self>) {
        let Some(request) = self.install_monitor_export_request.take() else {
            return;
        };
        self.install_monitor_pick = None;
        self.install_monitor_open = true;
        self.install_monitor_export_dir = Some(dir.clone());
        self.set_page(AppPage::Uninstaller, cx);
        self.install_monitor_file_error = None;
        self.install_monitor_transferring = true;
        let date_ms = now_ms();
        self.install_monitor_action_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let Some(text) = build_trace_file(request.id.as_deref(), date_ms) else {
                        return Err("No recorded install matched".to_string());
                    };
                    let dir_path = std::path::PathBuf::from(&dir);
                    if !dir_path.is_dir() {
                        return Err("That folder no longer exists.".to_string());
                    }
                    let path = dir_path.join(&request.file_name);
                    std::fs::write(&path, text).map_err(|error| error.to_string())?;
                    Ok(path.to_string_lossy().to_string())
                })
                .await;
            this.update(cx, |this, cx| {
                this.install_monitor_action_task = None;
                this.install_monitor_transferring = false;
                match result {
                    Ok(path) => {
                        this.install_monitor_exported_path = Some(path.clone());
                        this.notice = Some(format!("Exported to {path}"));
                    }
                    Err(error) => {
                        this.install_monitor_file_error = Some(format!("Couldn't export: {error}"))
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn open_exported_folder(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(dir) = std::path::Path::new(&path)
            .parent()
            .map(|dir| dir.to_string_lossy().to_string())
        else {
            return;
        };
        self.install_monitor_open = false;
        self.install_monitor_poll_task = None;
        self.set_page(AppPage::Explorer, cx);
        self.navigate(dir, cx);
        if let Some(index) = self
            .pane()
            .visible
            .iter()
            .position(|entry| entry.path.eq_ignore_ascii_case(&path))
        {
            self.select_only(index);
            self.scroll_to_entry(index);
        }
        cx.notify();
    }

    fn import_traces_from_path(&mut self, path: String, cx: &mut Context<Self>) {
        if self.install_monitor_transferring || self.install_monitor_action_task.is_some() {
            return;
        }
        self.install_monitor_file_error = None;
        self.install_monitor_transferring = true;
        self.install_monitor_action_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let metadata = std::fs::metadata(&path).map_err(|error| TraceFileError {
                        code: "importFailed",
                        message: error.to_string(),
                    })?;
                    if !metadata.is_file() {
                        return Err(TraceFileError {
                            code: "importFailed",
                            message: "that is not a file.".to_string(),
                        });
                    }
                    if metadata.len() > MAX_TRACE_FILE_BYTES {
                        return Err(TraceFileError {
                            code: "tooLarge",
                            message: String::new(),
                        });
                    }
                    let content = std::fs::read_to_string(&path).map_err(|error| TraceFileError {
                        code: "importFailed",
                        message: error.to_string(),
                    })?;
                    let summary = import_trace_file(&content)?;
                    Ok::<_, TraceFileError>((summary, list_traces()))
                })
                .await;
            this.update(cx, |this, cx| {
                this.install_monitor_action_task = None;
                this.install_monitor_transferring = false;
                match result {
                    Ok((summary, traces)) => {
                        this.install_monitor_traces = traces;
                        this.notice = Some(import_summary_text(&summary));
                    }
                    Err(error) => {
                        this.install_monitor_file_error =
                            Some(import_error_text(&error.code, &error.message));
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(crate) fn install_monitor_pick_bar(&mut self, cx: &mut Context<Self>) -> Div {
        let Some(pick) = self.install_monitor_pick else {
            return div();
        };
        let export_file = self
            .install_monitor_export_request
            .as_ref()
            .map(|request| request.file_name.clone());
        let current_dir = self.current_path().to_string();
        let (title, hint, icon) = match pick {
            InstallMonitorPick::Installer => (
                "Choose an installer",
                "Browse with RustEx. Double-click a folder to open it, or a .exe / .msi file to use it.",
                icons::DOWNLOAD,
            ),
            InstallMonitorPick::Traces => (
                "Choose a .prunetraces file",
                "Browse with RustEx. Double-click a folder to open it, or a .prunetraces file to import it.",
                icons::INFO,
            ),
            InstallMonitorPick::ExportFolder => (
                "Choose an export folder",
                "Open the folder where the .prunetraces file should be saved in RustEx, then click Export here.",
                icons::FOLDER_OPEN,
            ),
        };
        let selection = self.pane().selection.clone();
        let selected = (selection.len() == 1).then(|| selection[0].clone());
        let selected_ok = if pick == InstallMonitorPick::ExportFolder {
            export_folder_ok(&current_dir)
        } else {
            selected
                .as_deref()
                .is_some_and(|path| install_pick_path_ok(pick, path))
        };
        let selected_dir = selected
            .as_deref()
            .is_some_and(|path| std::path::Path::new(path).is_dir());
        let status = if pick == InstallMonitorPick::ExportFolder {
            if selected_ok {
                match export_file.as_deref() {
                    Some(file) => format!(
                        "Saves to: {}",
                        std::path::Path::new(&current_dir)
                            .join(file)
                            .to_string_lossy()
                    ),
                    None => format!("Saves to: {current_dir}"),
                }
            } else {
                "Open a folder on this PC.".to_string()
            }
        } else if let Some(path) = selected.as_deref() {
            if selected_ok {
                format!("Selected: {path}")
            } else if selected_dir {
                format!("Folder: {path}")
            } else {
                match pick {
                    InstallMonitorPick::Installer => "Choose a .exe or .msi file.".to_string(),
                    InstallMonitorPick::Traces => "Choose a .prunetraces file.".to_string(),
                    InstallMonitorPick::ExportFolder => String::new(),
                }
            }
        } else if selection.len() > 1 {
            format!("{} items selected. Select one file.", selection.len())
        } else {
            "Select a file in the pane below.".to_string()
        };
        let confirm_label = match pick {
            InstallMonitorPick::ExportFolder => "Export here",
            _ => "Use this file",
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(rgba(theme::accent_alpha(0x66)))
            .bg(rgb(theme::raised()))
            .occlude()
            .child(icons::icon(icon, 18., theme::accent()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .text_size(px(theme::FONT_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::text()))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(theme::FONT_META))
                            .text_color(rgb(theme::muted()))
                            .child(hint),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(if selected_ok { theme::accent() } else { theme::faint() }))
                            .child(status),
                    ),
            )
            .child(
                monitor_button("install-monitor-pick-cancel", "Cancel", true, false).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cancel_install_monitor_pick(cx);
                    }),
                ),
            )
            .child(
                monitor_button("install-monitor-pick-use", confirm_label, selected_ok, true)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.confirm_install_monitor_pick(cx);
                    })),
            )
    }

    fn ensure_monitor_poll(&mut self, cx: &mut Context<Self>) {
        if self.install_monitor_poll_task.is_some() || !monitor_needs_poll(self.monitor_status.state)
        {
            return;
        }
        self.install_monitor_poll_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(POLL_MS))
                    .await;
                let status = cx.background_spawn(async { monitor_status() }).await;
                let keep = this
                    .update(cx, |this, cx| this.apply_monitor_status(status, cx))
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }

    fn apply_monitor_status(&mut self, status: MonitorStatus, cx: &mut Context<Self>) -> bool {
        let state = status.state;
        self.monitor_status = status;
        if state != MonitorState::Snapshotting {
            self.install_monitor_starting = false;
        }
        let keep = self.install_monitor_open && monitor_needs_poll(state);
        if !keep {
            self.install_monitor_poll_task = None;
            if state == MonitorState::Done {
                self.install_monitor_traces = list_traces();
            }
        }
        cx.notify();
        keep
    }

    fn finish_monitored_install(&mut self, cx: &mut Context<Self>) {
        let state = self.monitor_status.state;
        if state == MonitorState::Analyzing || self.install_monitor_action_task.is_some() {
            return;
        }
        self.install_monitor_error = None;
        let status = finish_install_monitor();
        self.apply_monitor_status(status, cx);
        self.ensure_monitor_poll(cx);
    }

    fn cancel_monitored_install(&mut self, cx: &mut Context<Self>) {
        if self.monitor_status.state == MonitorState::Analyzing {
            return;
        }
        self.install_monitor_error = None;
        self.install_monitor_poll_task = None;
        self.monitor_status = cancel_install_monitor();
        self.install_monitor_starting = false;
        cx.notify();
    }

    fn delete_monitor_trace(&mut self, id: String, cx: &mut Context<Self>) {
        if self.install_monitor_action_task.is_some() {
            return;
        }
        self.install_monitor_action_task = Some(cx.spawn(async move |this, cx| {
            let (deleted, traces) = cx
                .background_spawn(async move {
                    let deleted = delete_trace(&id);
                    (deleted, list_traces())
                })
                .await;
            this.update(cx, |this, cx| {
                this.install_monitor_action_task = None;
                this.install_monitor_traces = traces;
                this.notice = Some(if deleted {
                    "Install trace deleted".to_string()
                } else {
                    "Couldn't delete the install trace".to_string()
                });
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn export_monitor_traces(&mut self, trace: Option<TraceSummary>, cx: &mut Context<Self>) {
        if self.install_monitor_transferring || self.install_monitor_action_task.is_some() {
            return;
        }
        let date_ms = now_ms();
        let (id, file_name) = match &trace {
            Some(trace) => (
                Some(trace.id.clone()),
                trace_file_name(Some(trace.program_name.as_deref().unwrap_or("")), date_ms),
            ),
            None => (None, trace_file_name(None, date_ms)),
        };
        self.install_monitor_exported_path = None;
        self.install_monitor_export_request = Some(InstallMonitorExportRequest { id, file_name });
        self.begin_install_monitor_pick(InstallMonitorPick::ExportFolder, cx);
    }

    pub(crate) fn install_monitor_modal(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let header = self.install_monitor_header(cx);
        let body = self.install_monitor_body(cx);
        div()
            .id("install-monitor-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme::scrim()))
            .occlude()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_install_monitor(cx);
            }))
            .child(
                div()
                    .id("install-monitor-panel")
                    .w(px((self.window_width - 48.).min(600.)))
                    .max_h(relative(0.85))
                    .rounded(px(theme::RADIUS_XL))
                    .border_1()
                    .border_color(rgba(theme::border_strong()))
                    .bg(rgb(theme::popover()))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .occlude()
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                    }))
                    .child(header)
                    .child(body),
            )
    }

    fn install_monitor_header(&mut self, cx: &mut Context<Self>) -> Div {
        let starting = self.install_monitor_starting;
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .px_5()
            .py_4()
            .border_b_1()
            .border_color(rgba(theme::border()))
            .child(
                div()
                    .font_family(theme::DISPLAY_FONT)
                    .text_size(px(theme::FONT_TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::text()))
                    .child("Install with monitoring"),
            )
            .child(
                ui::pill_button("install-monitor-close", "Close", icons::X)
                    .when(starting, |button| button.opacity(0.4))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_install_monitor(cx);
                    })),
            )
    }

    fn install_monitor_body(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let state = self.monitor_status.state;
        let starting = self.install_monitor_starting;
        let running = matches!(
            state,
            MonitorState::Installing | MonitorState::Exited | MonitorState::Analyzing
        );
        let content = if starting {
            self.install_monitor_starting_view()
        } else if running {
            self.install_monitor_running_view(cx)
        } else {
            self.install_monitor_idle_view(cx)
        };
        div()
            .id("install-monitor-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scrollbar_width(px(8.))
            .px_5()
            .py_4()
            .flex()
            .flex_col()
            .child(content)
    }

    fn install_monitor_starting_view(&self) -> Div {
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .py_8()
            .child(
                div()
                    .with_animation(
                        "monitor-starting-pulse",
                        Animation::new(millis(900)).repeat(),
                        |icon, delta| icon.opacity(0.35 + 0.65 * delta),
                    )
                    .child(icons::icon(icons::ROTATE_CW, 26., theme::accent())),
            )
            .child(
                div()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::text_soft()))
                    .child("Taking the \"before\" snapshot. This can take a minute."),
            )
    }

    fn install_monitor_running_view(&mut self, cx: &mut Context<Self>) -> Div {
        let state = self.monitor_status.state;
        let analyzing = state == MonitorState::Analyzing;
        let installer_path = self.monitor_status.installer_path.clone();
        let error = self.install_monitor_error.clone();
        let busy = self.install_monitor_action_task.is_some();
        let mut column = div()
            .flex()
            .flex_col()
            .gap_3()
            .py_2()
            .child(
                div()
                    .text_size(px(theme::FONT_UI))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme::text()))
                    .child(if analyzing {
                        "Comparing this PC with the \"before\" snapshot…"
                    } else {
                        "Install with monitoring"
                    }),
            );
        if let Some(path) = installer_path {
            column = column.child(
                div()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::muted()))
                    .line_height(relative(1.4))
                    .child(path),
            );
        }
        match state {
            MonitorState::Installing => {
                column = column.child(
                    div()
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::text_soft()))
                        .line_height(relative(1.45))
                        .child("The installer is running. Install the program as you normally would; RustEx is waiting for it."),
                );
            }
            MonitorState::Exited => {
                column = column.child(
                    div()
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::text_soft()))
                        .line_height(relative(1.45))
                        .child("The installer has closed. If the program is still installing in the background, wait for it to finish, then press Done installing."),
                );
            }
            MonitorState::Analyzing => {
                column = column.child(
                    div().flex().items_center().gap_3().child(
                        div()
                            .with_animation(
                                "monitor-analyzing-pulse",
                                Animation::new(millis(900)).repeat(),
                                |icon, delta| icon.opacity(0.35 + 0.65 * delta),
                            )
                            .child(icons::icon(icons::ROTATE_CW, 18., theme::accent())),
                    ),
                );
            }
            _ => {}
        }
        if let Some(error) = error {
            column = column.child(
                div()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::rose()))
                    .child(error),
            );
        }
        let can_press = !analyzing && !busy;
        column = column.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .pt_1()
                .child(
                    monitor_button("install-monitor-finish", "Done installing", can_press, true)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.finish_monitored_install(cx);
                        })),
                )
                .child(
                    monitor_button("install-monitor-cancel", "Cancel monitoring", can_press, false)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.cancel_monitored_install(cx);
                        })),
                ),
        );
        column
    }

    fn install_monitor_idle_view(&mut self, cx: &mut Context<Self>) -> Div {
        let state = self.monitor_status.state;
        let installer = self.install_monitor_installer.clone();
        let error = self.install_monitor_error.clone();
        let file_error = self.install_monitor_file_error.clone();
        let exported_path = self.install_monitor_exported_path.clone();
        let busy = self.install_monitor_transferring || self.install_monitor_action_task.is_some();
        let traces = self.install_monitor_traces.clone();
        let done_trace = if state == MonitorState::Done {
            self.monitor_status.trace.clone()
        } else {
            None
        };
        let failed = if state == MonitorState::Failed {
            Some(self.monitor_status.error.clone().unwrap_or_default())
        } else {
            None
        };
        let mut column = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::text_soft()))
                    .line_height(relative(1.45))
                    .child(INTRO),
            );
        if let Some(trace) = done_trace {
            let linked = match trace.program_name.as_deref() {
                Some(name) => format!("Recorded the install of {name}."),
                None => "The installer added no Add/Remove Programs entry, so this record is not linked to a program. You can delete it below.".to_string(),
            };
            let counts = format!(
                "Recorded: {} files and folders, {} registry entries, {} scheduled tasks, {} services.",
                trace.file_count, trace.registry_count, trace.task_count, trace.service_count
            );
            let mut summary = div()
                .flex()
                .flex_col()
                .gap_1()
                .px_3()
                .py_2()
                .rounded(px(theme::RADIUS_MD))
                .border_1()
                .border_color(rgba((theme::emerald() << 8) | 0x40))
                .bg(rgba((theme::emerald() << 8) | 0x14))
                .text_size(px(theme::FONT_META))
                .text_color(rgb(theme::emerald()))
                .line_height(relative(1.45))
                .child(linked)
                .child(counts);
            if trace.partial {
                summary = summary
                    .child("The snapshot stopped early to stay quick, so the record may be incomplete.");
            }
            column = column.child(summary);
        }
        if let Some(error) = failed {
            let message = if error.is_empty() {
                "Monitoring stopped.".to_string()
            } else {
                format!("Monitoring stopped: {error}")
            };
            column = column.child(
                div()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::rose()))
                    .line_height(relative(1.4))
                    .child(message),
            );
        }
        column = column.child(
            div()
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::muted()))
                .child("Installer"),
        );
        column = column.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .id("install-monitor-installer-field")
                        .flex_1()
                        .min_w_0()
                        .h(px(38.))
                        .px_3()
                        .rounded(px(theme::RADIUS_MD))
                        .border_1()
                        .border_color(rgba(theme::accent_alpha(0x66)))
                        .bg(rgb(theme::raised()))
                        .flex()
                        .items_center()
                        .gap_1()
                        .overflow_hidden()
                        .cursor_text()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::FONT_UI))
                        .child(if installer.is_empty() {
                            div().text_color(rgb(theme::faint())).child("A .exe or .msi file")
                        } else {
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(theme::text()))
                                .child(installer.clone())
                        })
                        .child(
                            div()
                                .w(px(1.))
                                .h(px(14.))
                                .flex_none()
                                .bg(rgb(theme::accent_soft())),
                        )
                        .child(div().flex_1()),
                )
                .child(
                    monitor_button("install-monitor-installer-browse", "Browse…", !busy, false)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.pick_installer_path(cx);
                        })),
                ),
        );
        if let Some(error) = error {
            column = column.child(
                div()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::rose()))
                    .line_height(relative(1.4))
                    .child(error),
            );
        }
        let can_start = !installer.trim().is_empty() && !busy;
        column = column.child(div().flex().child(
            monitor_button("install-monitor-start", "Start monitoring", can_start, true)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.start_monitored_install(cx);
                })),
        ));

        let traces_heading = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::muted()))
                    .child("Recorded installs"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        monitor_button("install-monitor-import-toggle", "Import…", !busy, false)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.pick_import_traces(cx);
                            })),
                    )
                    .when(!traces.is_empty(), |buttons| {
                        buttons.child(
                            monitor_button(
                                "install-monitor-export-all",
                                "Export all",
                                !busy,
                                false,
                            )
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.export_monitor_traces(None, cx);
                            })),
                        )
                    }),
            );
        let mut traces_section = div()
            .flex()
            .flex_col()
            .gap_2()
            .pt_3()
            .child(traces_heading);
        traces_section = traces_section.child(
            div()
                .text_size(px(theme::FONT_META))
                .text_color(rgb(theme::muted()))
                .line_height(relative(1.4))
                .child(HINT),
        );
        if let Some(error) = file_error {
            traces_section = traces_section.child(
                div()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::rose()))
                    .line_height(relative(1.4))
                    .child(error),
            );
        }
        if let Some(path) = exported_path {
            traces_section = traces_section.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded(px(theme::RADIUS_MD))
                    .border_1()
                    .border_color(rgba((theme::emerald() << 8) | 0x40))
                    .bg(rgba((theme::emerald() << 8) | 0x14))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(px(theme::FONT_META))
                                    .text_color(rgb(theme::emerald()))
                                    .child("Exported"),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::FONT_TINY))
                                    .text_color(rgb(theme::text_soft()))
                                    .child(path.clone()),
                            ),
                    )
                    .child(
                        monitor_button("install-monitor-open-folder", "Open folder", !busy, false)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.open_exported_folder(path.clone(), cx);
                            })),
                    ),
            );
        }
        if traces.is_empty() {
            traces_section = traces_section.child(
                div()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::muted()))
                    .child("No installs recorded yet."),
            );
        } else {
            let mut list = div()
                .flex()
                .flex_col()
                .rounded(px(theme::RADIUS_MD))
                .border_1()
                .border_color(rgba(theme::border()))
                .bg(rgb(theme::raised()))
                .overflow_hidden();
            for (index, trace) in traces.iter().enumerate() {
                let name = trace
                    .program_name
                    .clone()
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| "Not linked to a program".to_string());
                let not_here = trace_installed_here(
                    trace.registry_key.as_deref(),
                    trace.program_name.as_deref(),
                    &self.apps,
                ) == Some(false);
                let counts = format!(
                    "{} files and folders, {} registry entries",
                    trace.file_count, trace.registry_count
                );
                let trace_for_export = trace.clone();
                let trace_id = trace.id.clone();
                let mut title = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::text()))
                            .child(name),
                    );
                if not_here {
                    title = title.child(
                        div()
                            .flex_none()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(theme::RADIUS_XS))
                            .border_1()
                            .border_color(rgba(theme::border()))
                            .bg(rgba(theme::border_soft()))
                            .font_family(theme::MONO_FONT)
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::muted()))
                            .child("Not installed here"),
                    );
                }
                let row = div()
                    .when(index > 0, |row| {
                        row.border_t_1().border_color(rgba(theme::border_soft()))
                    })
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(title)
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(theme::FONT_META))
                                    .text_color(rgb(theme::muted()))
                                    .child(counts),
                            ),
                    )
                    .child(
                        monitor_button(
                            ("install-monitor-export", index),
                            "Export",
                            !busy,
                            false,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.export_monitor_traces(Some(trace_for_export.clone()), cx);
                        })),
                    )
                    .child(
                        monitor_button(
                            ("install-monitor-delete", index),
                            "Delete",
                            !busy,
                            false,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.delete_monitor_trace(trace_id.clone(), cx);
                        })),
                    );
                list = list.child(row);
            }
            traces_section = traces_section.child(list);
        }
        column = column.child(traces_section);
        column
    }
}

fn install_pick_path_ok(pick: InstallMonitorPick, path: &str) -> bool {
    if dfe_vfs::is_remote_path(path)
        || dfe_vfs::is_inside_recycle(path)
        || dfe_vfs::is_inside_archive(path)
    {
        return false;
    }
    let candidate = std::path::Path::new(path);
    if !candidate.is_file() {
        return false;
    }
    let extension = candidate
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match pick {
        InstallMonitorPick::Installer => extension == "exe" || extension == "msi",
        InstallMonitorPick::Traces => extension == "prunetraces",
        InstallMonitorPick::ExportFolder => false,
    }
}

fn export_folder_ok(dir: &str) -> bool {
    !dfe_vfs::is_remote_path(dir)
        && !dfe_vfs::is_inside_recycle(dir)
        && !dfe_vfs::is_inside_archive(dir)
        && std::path::Path::new(dir).is_dir()
}

fn monitor_needs_poll(state: MonitorState) -> bool {
    matches!(
        state,
        MonitorState::Snapshotting
            | MonitorState::Installing
            | MonitorState::Exited
            | MonitorState::Analyzing
    )
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

fn import_error_text(code: &str, message: &str) -> String {
    match code {
        "tooLarge" => {
            "That file is too large to be an install trace file (the limit is 16 MB).".to_string()
        }
        "notJson" => {
            "That file isn't an install trace file: it isn't readable JSON.".to_string()
        }
        "notTraceFile" => {
            "That file isn't an install trace file exported by RustEx.".to_string()
        }
        "newerVersion" => {
            "That file was exported by a newer version of RustEx. Update the app to import it.".to_string()
        }
        "tooMany" => {
            "That file holds more than 1000 install traces, more than RustEx imports at once.".to_string()
        }
        _ => format!("Couldn't import the file: {message}"),
    }
}

fn import_summary_text(summary: &TraceImportSummary) -> String {
    format!(
        "Install traces imported: {}. Already here, skipped: {}. Rejected: {}.",
        summary.imported, summary.skipped, summary.rejected
    )
}

fn monitor_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    enabled: bool,
    primary: bool,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    let mut button = div()
        .id(id)
        .h(px(28.))
        .px_3()
        .rounded(px(theme::RADIUS_SM))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap_1()
        .text_size(px(theme::FONT_UI))
        .font_weight(FontWeight::MEDIUM)
        .child(label);
    if primary {
        button = button
            .bg(rgb(theme::accent()))
            .text_color(rgb(theme::on_accent()));
        if enabled {
            button = button
                .cursor_pointer()
                .hover(|style| style.opacity(0.9))
                .active(|style| style.opacity(0.8));
        } else {
            button = button.opacity(0.4);
        }
    } else {
        button = button
            .border_1()
            .border_color(rgba(theme::border()))
            .bg(rgb(theme::raised()));
        if enabled {
            button = button
                .text_color(rgb(theme::text_soft()))
                .cursor_pointer()
                .hover(|style| {
                    style
                        .bg(rgb(theme::raised_hover()))
                        .border_color(rgba(theme::border_strong()))
                })
                .active(|style| style.opacity(0.8));
        } else {
            button = button
                .text_color(rgb(theme::faint()))
                .opacity(0.6);
        }
    }
    button
}
