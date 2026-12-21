//! Archive actions: create archives from a selection, extract them into their
//! folder, and edit entries inside an open archive.

use std::path::{Path, PathBuf};

use gpui::{Context, Div, ParentElement, Stateful, Styled, div, prelude::*};

use crate::app::ExplorerApp;

impl ExplorerApp {
    /// True when the current selection (or the open archive) can be extracted.
    pub(crate) fn can_extract(&self) -> bool {
        if dfe_vfs::is_inside_archive(&self.current_path()) {
            return true;
        }
        self.selected_entry()
            .is_some_and(|entry| dfe_vfs::archive::is_archive_file(&entry.path))
    }

    pub(crate) fn can_extract_target(&self, target: &str) -> bool {
        dfe_vfs::archive::is_archive_file(target)
    }

    /// Extract the selected archive rows into their own folder.
    pub(crate) fn extract_selected(&mut self, cx: &mut Context<Self>) {
        let mut jobs = Vec::new();
        if dfe_vfs::is_inside_archive(&self.current_path()) {
            if let Some((archive, _)) = dfe_vfs::archive::split_archive_path(&self.current_path()) {
                if let Some(parent) = Path::new(&archive).parent() {
                    let parent = parent.to_path_buf();
                    jobs.push((archive, parent));
                }
            }
        } else {
            for entry in self.pane().visible.iter() {
                if self.pane().selection.contains(&entry.path)
                    && dfe_vfs::archive::is_archive_file(&entry.path)
                {
                    if let Some(parent) = Path::new(&entry.path).parent() {
                        jobs.push((entry.path.clone(), parent.to_path_buf()));
                    }
                }
            }
        }
        self.start_extraction(jobs, cx);
    }

    /// Extract one archive picked from a menu outside the explorer listing.
    pub(crate) fn extract_target(&mut self, target: String, cx: &mut Context<Self>) {
        let mut jobs = Vec::new();
        if dfe_vfs::archive::is_archive_file(&target) {
            if let Some(parent) = Path::new(&target).parent() {
                let parent = parent.to_path_buf();
                jobs.push((target, parent));
            }
        }
        self.start_extraction(jobs, cx);
    }

    fn start_extraction(&mut self, jobs: Vec<(String, PathBuf)>, cx: &mut Context<Self>) {
        if jobs.is_empty() {
            self.notice = Some("Select an archive to extract".to_string());
            cx.notify();
            return;
        }
        self.notice = Some(if jobs.len() == 1 {
            format!(
                "Extracting {}…",
                Path::new(&jobs[0].0)
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| jobs[0].0.clone())
            )
        } else {
            format!("Extracting {} archives…", jobs.len())
        });
        cx.notify();

        self.extract_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let mut files = 0usize;
                    let mut failures = Vec::new();
                    for (archive, dest) in &jobs {
                        match dfe_vfs::extract_archive(archive, dest) {
                            Ok(count) => files += count,
                            Err(error) => failures.push(format!(
                                "{}: {error}",
                                Path::new(archive)
                                    .file_name()
                                    .map(|name| name.to_string_lossy().to_string())
                                    .unwrap_or_else(|| archive.clone())
                            )),
                        }
                    }
                    (files, failures)
                })
                .await;
            let (files, failures) = result;
            this.update(cx, |this, cx| {
                this.extract_task = None;
                this.notice = Some(if failures.is_empty() {
                    format!("Extracted {files} file(s)")
                } else {
                    format!(
                        "Extracted {files} file(s), {} failed: {}",
                        failures.len(),
                        failures.join("; ")
                    )
                });
                this.refresh(cx);
            })
            .ok();
        }));
    }

    /// Read-only banner text shown while browsing inside an archive.
    pub(crate) fn archive_banner(&self) -> Option<Stateful<Div>> {
        if !dfe_vfs::is_inside_archive(&self.current_path()) {
            return None;
        }
        Some(
            div()
                .id("archive-banner")
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_1()
                .bg(gpui::rgba(crate::theme::accent_wash()))
                .border_b_1()
                .border_color(gpui::rgba(crate::theme::border_soft()))
                .text_size(gpui::px(crate::theme::FONT_TINY))
                .text_color(gpui::rgb(crate::theme::muted()))
                .child(
                    "Archive - changes are written back when you add, rename or delete items. \
                     \"Extract here\" unpacks it.",
                ),
        )
    }

    /// True when the selection can be packed into a new archive here.
    pub(crate) fn can_add_to_archive(&self) -> bool {
        !self.recycle_view()
            && !dfe_vfs::is_archive_path(&self.current_path())
            && !dfe_vfs::is_remote_path(&self.current_path())
            && !self.pane().selection.is_empty()
            && self
                .pane()
                .selection
                .iter()
                .all(|path| !dfe_vfs::is_archive_path(path) && Path::new(path).exists())
    }

    /// Pack the selected files and folders into a new archive next to them.
    pub(crate) fn add_selection_to_archive(
        &mut self,
        format: dfe_vfs::ArchiveFormat,
        cx: &mut Context<Self>,
    ) {
        let sources: Vec<PathBuf> = self
            .pane()
            .selection
            .iter()
            .map(PathBuf::from)
            .collect();
        if sources.is_empty() {
            self.notice = Some("Select files or folders to archive".to_string());
            cx.notify();
            return;
        }
        let dir = PathBuf::from(self.current_path());
        if !dir.is_dir() || dfe_vfs::is_archive_path(&self.current_path()) {
            self.notice = Some("Archives can only be created in a folder on disk".to_string());
            cx.notify();
            return;
        }
        let stem = if sources.len() == 1 {
            sources[0]
                .file_stem()
                .and_then(|stem| stem.to_str())
                .filter(|stem| !stem.is_empty())
                .unwrap_or("Archive")
                .to_string()
        } else {
            "Archive".to_string()
        };
        let dest = unique_archive_path(&dir, &stem, format);
        let dest_name = dest
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| dest.to_string_lossy().to_string());
        let count = sources.len();
        let target = dest.to_string_lossy().to_string();
        self.start_archive_job(
            &format!("Compressing {count} item(s)…"),
            Some(target),
            move || {
                let files = dfe_vfs::create_archive(&dest, &sources, format)?;
                Ok(format!("Created {dest_name} with {files} file(s)"))
            },
            cx,
        );
    }

    /// Apply edits inside the open archive and reload the listing.
    pub(crate) fn archive_edit_changes(
        &mut self,
        changes: Vec<dfe_vfs::ArchiveChange>,
        busy: &'static str,
        select: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some((archive, _)) = dfe_vfs::archive::split_archive_path(&self.current_path())
        else {
            self.notice = Some("Open an archive folder first".to_string());
            cx.notify();
            return;
        };
        self.start_archive_job(
            busy,
            select,
            move || {
                let files = dfe_vfs::edit_archive(&archive, &changes)?;
                Ok(format!("Archive updated - {files} file(s)"))
            },
            cx,
        );
    }

    /// A unique entry name in the folder currently shown (inside an archive).
    pub(crate) fn unique_inner_name(&self, wanted: &str, is_dir: bool) -> String {
        let taken = |candidate: &str| {
            self.pane()
                .visible
                .iter()
                .any(|entry| entry.name.eq_ignore_ascii_case(candidate))
        };
        if !taken(wanted) {
            return wanted.to_string();
        }
        let (stem, extension) = if is_dir {
            (wanted.to_string(), None)
        } else {
            let path = Path::new(wanted);
            (
                path.file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or(wanted)
                    .to_string(),
                path.extension().and_then(|ext| ext.to_str()),
            )
        };
        for index in 2.. {
            let candidate = match extension {
                Some(extension) => format!("{stem} ({index}).{extension}"),
                None => format!("{stem} ({index})"),
            };
            if !taken(&candidate) {
                return candidate;
            }
        }
        unreachable!()
    }

    /// Run one archive write job off the UI thread and refresh when it lands.
    fn start_archive_job(
        &mut self,
        busy: &str,
        select: Option<String>,
        job: impl FnOnce() -> Result<String, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.archive_task.is_some() {
            self.notice = Some("An archive job is still running".to_string());
            cx.notify();
            return;
        }
        self.notice = Some(busy.to_string());
        cx.notify();
        self.archive_task = Some(cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { job() }).await;
            this.update(cx, |this, cx| {
                this.archive_task = None;
                match result {
                    Ok(message) => this.notice = Some(message),
                    Err(error) => this.notice = Some(format!("Archive update failed: {error}")),
                }
                let _ = this.tab_mut().load();
                if let Some(path) = select {
                    this.pane_mut().selection = vec![path];
                    this.pane_mut().anchor = None;
                }
                this.refresh_visible();
                cx.notify();
            })
            .ok();
        }));
    }
}

fn unique_archive_path(
    dir: &Path,
    stem: &str,
    format: dfe_vfs::ArchiveFormat,
) -> PathBuf {
    let extension = format.extension();
    let first = dir.join(format!("{stem}.{extension}"));
    if !first.exists() {
        return first;
    }
    for index in 2.. {
        let candidate = dir.join(format!("{stem} ({index}).{extension}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!()
}
