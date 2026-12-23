//! Right-click menu for files, folders and empty space.
use std::path::Path;
use gpui::{
    ClickEvent, Context, Div, InteractiveElement, MouseButton, MouseDownEvent, ParentElement,
    Stateful, StatefulInteractiveElement, Styled, anchored, div, point, prelude::*, px, rgb,
    rgba,
};
use crate::app::{
    AppPage, ContextAction, ContextSubmenu, ExplorerApp, FileClipboard, FileClipboardMode,
    blank_bitmap, menu_divider, open_path, same_path,
};
use crate::icons;
use crate::{theme, ui};

impl ExplorerApp {
    fn run_context_action(
        &mut self,
        action: ContextAction,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let target = self
            .context_menu
            .as_ref()
            .and_then(|menu| menu.target.clone());
        self.context_menu = None;
        if let Some(target) = target {
        }
    }
    /// A menu row that opens a flyout panel to its right on hover or click.
    /// The flyout is positioned against the row, so it lines up with it.
    fn context_submenu_parent(
        &mut self,
        label: &'static str,
        icon: &'static [u8],
        open: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let row = div()
            .id("ctx-add-archive")
            .h(px(30.))
            .px_2()
            .rounded(px(theme::RADIUS_SM))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_size(px(theme::FONT_UI))
            .text_color(rgb(theme::text_soft()))
            .when(open, |item| item.bg(rgba(theme::hover())))
            .hover(|style| style.bg(rgba(theme::hover())))
            .active(|style| style.opacity(0.8))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if *hovered {
                    if let Some(menu) = this.context_menu.as_mut() {
                        menu.submenu = Some(ContextSubmenu::Archive);
                        menu.row_hovered = true;
                        menu.flyout_hovered = false;
                        cx.notify();
                    }
                }
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(menu) = this.context_menu.as_mut() {
                    menu.submenu = if menu.submenu == Some(ContextSubmenu::Archive) {
                        None
                    } else {
                        Some(ContextSubmenu::Archive)
                    };
                    cx.notify();
                }
                cx.stop_propagation();
            }))
            .child(icons::icon(icon, 14., theme::muted()))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(icons::icon(icons::CHEVRON_RIGHT, 12., theme::faint()));
        let mut wrap = div()
            .id("ctx-add-archive-wrap")
            .relative()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered {
                    if let Some(menu) = this.context_menu.as_mut() {
                        menu.row_hovered = false;
                        // Schedule close after delay, but only if still the expected submenu and not hovering flyout
                        cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(300))
                                .await;
                            this.update(cx, |this, cx| {
                                if menu.submenu == Some(ContextSubmenu::Archive)
                                    && !menu.row_hovered
                                    && !menu.flyout_hovered
                                {
                                    menu.submenu = None;
                                    menu.row_hovered = false;
                                    menu.flyout_hovered = false;
                                    cx.notify();
                                }
                            })
                            .ok();
                        })
                        .detach();
                    }
                }
            }))
            .child(row);
        if open {
            let mut submenu = div()
                .id("context-archive-submenu")
                .absolute()
                .left(px(214.))
                .top(px(-4.))
                .w(px(212.))
                .p_1()
                .rounded(px(theme::RADIUS_LG))
                .border_1()
                .border_color(rgba(theme::border_strong()))
                .bg(rgb(theme::popover()))
                .shadow_lg()
                .flex()
                .flex_col()
                .gap_0p5()
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()));
            // Flyout on_hover: track that we're over the flyout
            submenu = submenu.on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if let Some(menu) = this.context_menu.as_mut() {
                    if *hovered {
                        menu.flyout_hovered = true;
                        cx.notify();
                    } else {
                        menu.flyout_hovered = false;
                        // Schedule close after delay, but only if still the expected submenu and not hovering row
                        cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(300))
                                .await;
                            this.update(cx, |this, cx| {
                                if menu.submenu == Some(ContextSubmenu::Archive)
                                    && !menu.row_hovered
                                    && !menu.flyout_hovered
                                {
                                    menu.submenu = None;
                                    menu.row_hovered = false;
                                    menu.flyout_hovered = false;
                                    cx.notify();
                                }
                            })
                            .ok();
                        })
                        .detach();
                    }
                }
            }));
            submenu = submenu
                .child(self.context_archive_item(
                    "Add to ZIP",
                    ".zip",
                    ContextAction::AddToZip,
                    cx,
                ))
                .child(self.context_archive_item(
                    "Add to 7z",
                    ".7z",
                    ContextAction::AddTo7z,
                    cx,
                ))
                .child(self.context_archive_item(
                    "Add to tar.zst",
                    ".tar.zst",
                    ContextAction::AddToTarZst,
                    cx,
                ))
                .child(self.context_archive_item(
                    "Add to RAR",
                    if dfe_vfs::can_create_rar() {
                        ".rar"
                    } else {
                        "needs WinRAR"
                    },
                    ContextAction::AddToRar,
                    cx,
                ));
            wrap = wrap.child(submenu);
        }
        wrap
    }
    /// The "Send to" flyout: the same entries Explorer shows, read from the
    /// user's SendTo folder.
    fn context_sendto_parent(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let open = self
            .context_menu
            .as_ref()
            .is_some_and(|menu| menu.submenu == Some(ContextSubmenu::SendTo));
        let targets = dfe_vfs::send_to_targets();
        let row = div()
            .id("ctx-sendto")
            .h(px(30.))
            .px_2()
            .rounded(px(theme::RADIUS_SM))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_size(px(theme::FONT_UI))
            .text_color(rgb(theme::text_soft()))
            .when(open, |item| item.bg(rgba(theme::hover())))
            .hover(|style| style.bg(rgba(theme::hover())))
            .active(|style| style.opacity(0.8))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if *hovered {
                    if let Some(menu) = this.context_menu.as_mut() {
                        menu.submenu = Some(ContextSubmenu::SendTo);
                        menu.row_hovered = true;
                        menu.flyout_hovered = false;
                        cx.notify();
                    }
                }
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(menu) = this.context_menu.as_mut() {
                    menu.submenu = if menu.submenu == Some(ContextSubmenu::SendTo) {
                        None
                    } else {
                        Some(ContextSubmenu::SendTo)
                    };
                    cx.notify();
                }
                cx.stop_propagation();
            }))
            .child(icons::icon(icons::EXTERNAL_LINK, 14., theme::muted()))
            .child(div().flex_1().min_w_0().truncate().child("Send to"))
            .child(icons::icon(icons::CHEVRON_RIGHT, 12., theme::faint()));
        let mut wrap = div()
            .id("ctx-sendto-wrap")
            .relative()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered {
                    if let Some(menu) = this.context_menu.as_mut() {
                        menu.row_hovered = false;
                        // Schedule close after delay, but only if still the expected submenu and not hovering flyout
                        cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(300))
                                .await;
                            this.update(cx, |this, cx| {
                                if menu.submenu == Some(ContextSubmenu::SendTo)
                                    && !menu.row_hovered
                                    && !menu.flyout_hovered
                                {
                                    menu.submenu = None;
                                    menu.row_hovered = false;
                                    menu.flyout_hovered = false;
                                    cx.notify();
                                }
                            })
                            .ok();
                        })
                        .detach();
                    }
                }
            }))
            .child(row);
        if open {
            let mut submenu = div()
                .id("context-sendto-submenu")
                .absolute()
                .left(px(214.))
                .top(px(-4.))
                .w(px(212.))
                .p_1()
                .rounded(px(theme::RADIUS_LG))
                .border_1()
                .border_color(rgba(theme::border_strong()))
                .bg(rgb(theme::popover()))
                .shadow_lg()
                .flex()
                .flex_col()
                .gap_0p5()
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()));
            // Flyout on_hover: track that we're over the flyout
            submenu = submenu.on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if let Some(menu) = this.context_menu.as_mut() {
                    if *hovered {
                        menu.flyout_hovered = true;
                        cx.notify();
                    } else {
                        menu.flyout_hovered = false;
                        // Schedule close after delay, but only if still the expected submenu and not hovering row
                        cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(300))
                                .await;
                            this.update(cx, |this, cx| {
                                if menu.submenu == Some(ContextSubmenu::SendTo)
                                    && !menu.row_hovered
                                    && !menu.flyout_hovered
                                {
                                    menu.submenu = None;
                                    menu.row_hovered = false;
                                    menu.flyout_hovered = false;
                                    cx.notify();
                                }
                            })
                            .ok();
                        })
                        .detach();
                    }
                }
            }));
            if targets.is_empty() {
                submenu = submenu.child(
                    div()
                        .px_2()
                        .py_1p5()
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::faint()))
                        .child("Nothing in SendTo"),
                );
            }
            for (label, path) in targets {
                submenu = submenu.child(
                    div()
                        .id(format!("ctx-sendto-{label}"))
                        .h(px(30.))
                        .px_2()
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::text_soft()))
                        .hover(|style| style.bg(rgba(theme::hover())))
                        .active(|style| style.opacity(0.8))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.context_menu = None;
                            this.send_selection_to(path.clone(), cx);
                        }))
                        .child(icons::icon(icons::EXTERNAL_LINK, 14., theme::muted()))
                        .child(div().flex_1().min_w_0().truncate().child(label)),
                );
            }
            wrap = wrap.child(submenu);
        }
        wrap
    }
    /// One archive format in the "Add to archive" flyout.
    fn context_archive_item(
        &mut self,
        label: &'static str,
        hint: &'static str,
        action: ContextAction,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(("ctx-archive", action as usize))
            .h(px(30.))
            .px_2()
            .rounded(px(theme::RADIUS_SM))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_size(px(theme::FONT_UI))
            .text_color(rgb(theme::text_soft()))
            .hover(|style| style.bg(rgba(theme::hover())))
            .active(|style| style.opacity(0.8))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.run_context_action(action, window, cx);
            }))
            .child(icons::icon(icons::ARCHIVE, 14., theme::muted()))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(
                div()
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::faint()))
                    .child(hint),
            )
    }
    pub(crate) fn send_copy_to(
        &mut self,
        destination: String,
        sources: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.notice = Some(format!("Sending {} item(s)…", sources.len()));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (done, failed) = cx
                .background_spawn(async move {
                    let progress = dfe_vfs::TransferProgress::default();
                    let mut done = 0usize;
                    let mut failed = 0usize;
                    for source in &sources {
                        let path = Path::new(source);
                        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                            failed += 1;
                            continue;
                        };
                        let target = crate::app::unique_target(
                            Path::new(&destination),
                            name,
                            path.is_dir(),
                        );
                        match dfe_vfs::copy_tree(path, &target, &progress) {
                            Ok(outcome) if !outcome.cancelled => done += 1,
                            _ => failed += 1,
                        }
                    }
                    (done, failed)
                })
                .await;
            this.update(cx, |this, cx| {
                this.notice = Some(if failed == 0 {
                    format!("Sent {done} item(s)")
                } else {
                    format!("Sent {done}, {failed} failed")
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
    pub(crate) fn context_menu_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(menu) = self.context_menu.clone() else {
            return div().id("context-empty");
        };
        let mut panel = div()
            .id("context-panel")
            .w(px(224.))
            .p_1()
            .rounded(px(theme::RADIUS_LG))
            .border_1()
            .border_color(rgba(theme::border_strong()))
            .bg(rgb(theme::popover()))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap_0p5()
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()));
        div()
            .id("context-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.context_menu = None;
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.context_menu = None;
                    cx.notify();
                }),
            )
            .child(
                anchored()
                    .position(point(px(menu.x), px(menu.y)))
                    .snap_to_window()
                    .child(panel),
            )
    }
}
pub(crate) fn open_with(path: &str) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("rundll32")
            .arg("shell32.dll,OpenAs_RunDLL")
            .arg(path)
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(path).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}