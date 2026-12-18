//! Archive actions: extract an archive into its folder.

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
                .bg(gpui::rgba(crate::theme::ACCENT_WASH))
                .border_b_1()
                .border_color(gpui::rgba(crate::theme::BORDER_SOFT))
                .text_size(gpui::px(crate::theme::FONT_TINY))
                .text_color(gpui::rgb(crate::theme::MUTED))
                .child("Archive - read-only. Use \"Extract here\" to unpack it."),
        )
    }
}
