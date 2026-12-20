//! The GitHub update check and the "Update available" prompt.
//!
//! The check runs at most once a week (see `dfe_vfs::update`), quietly, at
//! launch. When a newer release exists the user can install it from here: the
//! setup exe is downloaded and started elevated, then the app quits so the
//! installer can replace it.

use gpui::{
    AppContext, ClickEvent, Context, Div, FontWeight, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, div, prelude::*, px, rgb, rgba,
};

use crate::app::ExplorerApp;
use crate::icons;
use crate::state::format_bytes;
use crate::{theme, ui};

/// The update check's state: the release on offer and its download.
#[derive(Clone, Default)]
pub struct UpdateState {
    /// A newer release waiting for the user's answer.
    pub available: Option<dfe_vfs::update::ReleaseInfo>,
    /// The setup installer is downloading right now.
    pub downloading: bool,
    /// The last download error, shown inside the prompt.
    pub error: Option<String>,
}

impl ExplorerApp {
    /// Check GitHub for a newer release, at most once a week.
    pub(crate) fn start_update_check(&mut self, cx: &mut Context<Self>) {
        self.check_updates(false, cx);
    }

    /// The user asked explicitly; ignore the weekly interval.
    pub(crate) fn check_updates_now(&mut self, cx: &mut Context<Self>) {
        self.check_updates(true, cx);
    }

    fn check_updates(&mut self, explicit: bool, cx: &mut Context<Self>) {
        if self.update_task.is_some() {
            if explicit {
                self.notice = Some("An update check is already running".to_string());
                cx.notify();
            }
            return;
        }
        let now = dfe_vfs::update::now_seconds();
        if !explicit && !dfe_vfs::update::check_due(self.settings.update_checked_at, now) {
            return;
        }
        // Recorded before the request: a failed check waits for the next
        // week instead of retrying on every launch.
        self.settings.update_checked_at = now;
        dfe_vfs::settings::save(&self.settings);
        if explicit {
            self.notice = Some("Checking for updates…".to_string());
        }
        self.update_task = Some(cx.spawn(async move |this, cx| {
            let fetched = cx
                .background_spawn(async { dfe_vfs::update::fetch_latest() })
                .await;
            this.update(cx, |this, cx| {
                this.update_task = None;
                match fetched {
                    Ok(release)
                        if dfe_vfs::update::is_newer(
                            &release.version,
                            env!("CARGO_PKG_VERSION"),
                        ) =>
                    {
                        // An automatic check respects "Skip this version";
                        // an explicit one shows what the user asked for.
                        if explicit || release.version != this.settings.update_skipped {
                            this.update.available = Some(release);
                            this.update.error = None;
                        }
                    }
                    Ok(_) => {
                        if explicit {
                            this.notice = Some("Disk File Explorer is up to date".to_string());
                        }
                    }
                    Err(error) => {
                        if explicit {
                            this.notice = Some(error);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Close the prompt without installing anything.
    pub(crate) fn dismiss_update(&mut self, cx: &mut Context<Self>) {
        if self.update.downloading {
            return;
        }
        self.update.available = None;
        self.update.error = None;
        cx.notify();
    }

    /// Never offer this version again; the next release prompts afresh.
    pub(crate) fn skip_update_version(&mut self, cx: &mut Context<Self>) {
        if self.update.downloading {
            return;
        }
        if let Some(release) = self.update.available.take() {
            self.settings.update_skipped = release.version;
            dfe_vfs::settings::save(&self.settings);
        }
        self.update.error = None;
        cx.notify();
    }

    /// Download the setup exe and start it, then leave so it can replace the
    /// running app. On platforms without an installer, open the release page.
    pub(crate) fn install_update(&mut self, cx: &mut Context<Self>) {
        if self.update.downloading || self.update_task.is_some() {
            return;
        }
        let Some(release) = self.update.available.clone() else {
            return;
        };
        let Some(asset) = release.installer().cloned() else {
            crate::app::open_path(&release.page_url);
            self.update.available = None;
            cx.notify();
            return;
        };
        self.update.downloading = true;
        self.update.error = None;
        cx.notify();
        self.update_task = Some(cx.spawn(async move |this, cx| {
            let downloaded = cx
                .background_spawn(async move {
                    let dir = std::env::temp_dir().join("disk-file-explorer-update");
                    let path = dir.join("DiskFileExplorer-Setup.exe");
                    dfe_vfs::update::download(&asset.url, &path)?;
                    Ok::<std::path::PathBuf, String>(path)
                })
                .await;
            this.update(cx, |this, cx| {
                this.update_task = None;
                this.update.downloading = false;
                match downloaded {
                    Ok(path) => {
                        let args = [
                            "/SILENT".to_string(),
                            "/NORESTART".to_string(),
                            "/CLOSEAPPLICATIONS".to_string(),
                        ];
                        if dfe_vfs::run_elevated_detached(&path.to_string_lossy(), &args) {
                            // The installer needs the exe unlocked; quit now
                            // and let the watchdog finish the exit.
                            cx.quit();
                            std::thread::spawn(|| {
                                std::thread::sleep(std::time::Duration::from_millis(1200));
                                std::process::exit(0);
                            });
                        } else {
                            this.update.error =
                                Some("The installer could not be started".to_string());
                        }
                    }
                    Err(error) => this.update.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    pub(crate) fn update_modal(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(release) = self.update.available.clone() else {
            return div().id("update-modal-empty");
        };
        let downloading = self.update.downloading;
        let error = self.update.error.clone();
        let installer = release.installer().cloned();
        let page_url = release.page_url.clone();
        let version = release.version.clone();
        let current = env!("CARGO_PKG_VERSION");
        let body = match &installer {
            Some(asset) if asset.size > 0 => format!(
                "Disk File Explorer {version} is available - you have {current}. The Windows installer is {} and installs over the running app.",
                format_bytes(asset.size)
            ),
            _ => format!("Disk File Explorer {version} is available - you have {current}."),
        };
        div()
            .id("update-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme::SCRIM))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.dismiss_update(cx);
            }))
            .child(
                div()
                    .id("update-panel")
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
                                    .bg(rgb(theme::FOLDER_PERIWINKLE))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icons::icon(
                                        icons::DOWNLOAD,
                                        16.,
                                        theme::ON_FOLDER_PERIWINKLE,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::FONT_HEADLINE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT))
                                    .child("Update available"),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::MUTED))
                            .child(body),
                    )
                    .when_some(error, |panel, error| {
                        panel.child(
                            div()
                                .text_size(px(theme::FONT_META))
                                .text_color(rgb(theme::ROSE))
                                .child(error),
                        )
                    })
                    .when(downloading, |panel| {
                        panel.child(
                            div()
                                .text_size(px(theme::FONT_META))
                                .text_color(rgb(theme::MUTED))
                                .child("Downloading the installer…"),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .pt_2()
                            .child(
                                div()
                                    .id("update-notes")
                                    .text_size(px(theme::FONT_META))
                                    .text_color(rgb(theme::MUTED))
                                    .cursor_pointer()
                                    .hover(|style| style.text_color(rgb(theme::ACCENT)))
                                    .on_click(cx.listener(move |_, _: &ClickEvent, _, _| {
                                        crate::app::open_path(&page_url);
                                    }))
                                    .child("Release notes"),
                            )
                            .child(div().flex_1())
                            .when(!downloading, |row| {
                                row.child(
                                    ui::pill_button(
                                        "update-skip",
                                        "Skip this version",
                                        icons::CHECK,
                                    )
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _, cx| {
                                            this.skip_update_version(cx);
                                        },
                                    )),
                                )
                                .child(
                                    ui::pill_button("update-later", "Later", icons::X).on_click(
                                        cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.dismiss_update(cx);
                                        }),
                                    ),
                                )
                            })
                            .child(
                                div()
                                    .id("update-now")
                                    .h(px(28.))
                                    .px_2()
                                    .rounded(px(theme::RADIUS_SM))
                                    .border_1()
                                    .border_color(rgba(theme::accent_alpha(0x55)))
                                    .bg(rgba(theme::accent_alpha(0x12)))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .cursor_pointer()
                                    .text_size(px(theme::FONT_UI))
                                    .text_color(rgb(theme::ACCENT))
                                    .when(downloading, |button| button.opacity(0.6))
                                    .hover(|style| style.bg(rgba(theme::accent_alpha(0x22))))
                                    .active(|style| style.opacity(0.8))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.install_update(cx);
                                    }))
                                    .child(icons::icon(icons::DOWNLOAD, 13., theme::ACCENT))
                                    .child(if downloading {
                                        "Downloading…"
                                    } else if installer.is_some() {
                                        "Update now"
                                    } else {
                                        "Open release page"
                                    }),
                            ),
                    ),
            )
    }
}
