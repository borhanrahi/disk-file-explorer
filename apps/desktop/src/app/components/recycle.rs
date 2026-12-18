//! Recycle Bin actions: restore, purge and empty.

use gpui::{AppContext, Context};

use crate::app::ExplorerApp;

impl ExplorerApp {
    /// True while the Recycle Bin pseudo folder is the open location.
    pub(crate) fn recycle_view(&self) -> bool {
        dfe_vfs::is_recycle_path(&self.current_path())
    }

    /// Put every selected recycled item back where it came from.
    pub(crate) fn restore_selection(&mut self, cx: &mut Context<Self>) {
        let paths = self.selection.clone();
        if paths.is_empty() {
            return;
        }
        let mut restored = 0usize;
        let mut last = String::new();
        let mut failures = Vec::new();
        for path in &paths {
            match dfe_vfs::restore_recycled(path) {
                Ok(destination) => {
                    restored += 1;
                    last = destination;
                }
                Err(error) => failures.push(error),
            }
        }
        self.notice = Some(match failures.first() {
            None if restored == 1 => format!("Restored to {last}"),
            None => format!("Restored {restored} item(s)"),
            Some(error) => format!("Restored {restored}, {} failed: {error}", failures.len()),
        });
        self.reload_recycle(cx);
    }

    /// Delete the selected recycled items for good.
    pub(crate) fn purge_selection(&mut self, cx: &mut Context<Self>) {
        let paths = self.selection.clone();
        if paths.is_empty() {
            return;
        }
        let mut removed = 0usize;
        let mut failed = 0usize;
        for path in &paths {
            match dfe_vfs::purge_recycled(path) {
                Ok(()) => removed += 1,
                Err(_) => failed += 1,
            }
        }
        self.notice = Some(if failed == 0 {
            format!("Deleted {removed} item(s) permanently")
        } else {
            format!("Deleted {removed}, {failed} failed")
        });
        self.reload_recycle(cx);
    }

    pub(crate) fn empty_recycle_now(&mut self, cx: &mut Context<Self>) {
        if self.recycle_task.is_some() {
            return;
        }
        self.notice = Some("Emptying the Recycle Bin…".to_string());
        cx.notify();
        self.recycle_task = Some(cx.spawn(async move |this, cx| {
            let emptied = cx
                .background_spawn(async { dfe_vfs::empty_recycle_bin() })
                .await;
            this.update(cx, |this, cx| {
                this.recycle_task = None;
                this.notice = Some(if emptied {
                    "Recycle Bin emptied".to_string()
                } else {
                    "Could not empty the Recycle Bin".to_string()
                });
                this.reload_recycle(cx);
            })
            .ok();
        }));
    }

    /// Opening a recycled row restores it first, the way Explorer does.
    pub(crate) fn open_recycled(&mut self, entry: dfe_core::EntryInfo, cx: &mut Context<Self>) {
        match dfe_vfs::restore_recycled(&entry.path) {
            Ok(destination) => {
                self.notice = Some(format!("Restored to {destination}"));
                if entry.kind == dfe_core::EntryKind::File {
                    crate::app::open_path(&destination);
                }
            }
            Err(error) => self.notice = Some(error),
        }
        self.reload_recycle(cx);
    }

    fn reload_recycle(&mut self, cx: &mut Context<Self>) {
        self.scan_cache.clear();
        let _ = self.tab_mut().load();
        self.selection.clear();
        self.anchor = None;
        self.refresh_visible();
        cx.notify();
    }
}
