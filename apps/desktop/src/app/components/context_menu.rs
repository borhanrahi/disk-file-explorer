//! Right-click menu for files, folders and empty space.

use gpui::{
    ClickEvent, Context, Div, MouseButton, MouseDownEvent, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, div, prelude::*, px, rgb, rgba,
};

use crate::app::{ContextAction, ExplorerApp, menu_divider, reveal_path};
use crate::icons;
use crate::{theme, ui};

impl ExplorerApp {
    fn run_context_action(&mut self, action: ContextAction, cx: &mut Context<Self>) {
        self.context_menu = None;
        match action {
            ContextAction::Open => self.open_selected(cx),
            ContextAction::NewTab => {
                let selected = self.selected_entry().map(|entry| entry.path.clone());
                let target = match selected {
                    Some(path) if std::path::Path::new(&path).is_dir() => path,
                    Some(path) => std::path::Path::new(&path)
                        .parent()
                        .map(|parent| parent.to_string_lossy().to_string())
                        .unwrap_or_else(|| self.current_path()),
                    None => self.current_path(),
                };
                self.new_tab(cx);
                self.navigate(target, cx);
            }
            ContextAction::ContainingFolder => {
                let parent = self.selected_entry().and_then(|entry| {
                    std::path::Path::new(&entry.path)
                        .parent()
                        .map(|parent| parent.to_string_lossy().to_string())
                });
                if let Some(parent) = parent {
                    self.navigate(parent, cx);
                }
            }
            ContextAction::OpenWith => {
                if let Some(entry) = self.selected_entry() {
                    open_with(&entry.path);
                }
            }
            ContextAction::Properties => self.details_open = true,
            ContextAction::QuickLook => self.open_quick_look(cx),
            ContextAction::Rename => self.begin_rename(cx),
            ContextAction::Copy => self.copy_selection(false, cx),
            ContextAction::Cut => self.copy_selection(true, cx),
            ContextAction::Paste => self.paste(cx),
            ContextAction::Delete => self.delete_selected(cx),
            ContextAction::CopyPath => {
                let path = self
                    .selected_entry()
                    .map(|entry| entry.path.clone())
                    .unwrap_or_else(|| self.current_path());
                self.copy_path(path, cx);
            }
            ContextAction::Reveal => {
                if let Some(entry) = self.selected_entry() {
                    reveal_path(&entry.path);
                }
            }
            ContextAction::NewFolder => self.new_folder(cx),
            ContextAction::Terminal => self.open_terminal(cx),
            ContextAction::Refresh => self.refresh(cx),
        }
        cx.notify();
    }

    fn context_item(
        &mut self,
        label: &'static str,
        icon: &'static [u8],
        action: ContextAction,
        shortcut: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(("ctx", action as usize))
            .h(px(30.))
            .px_2()
            .rounded(px(theme::RADIUS_SM))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_size(px(theme::FONT_UI))
            .text_color(rgb(theme::TEXT_SOFT))
            .hover(|style| style.bg(rgba(theme::HOVER)))
            .active(|style| style.opacity(0.8))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.run_context_action(action, cx);
            }))
            .child(icons::icon(icon, 14., theme::MUTED))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .when_some(shortcut, |item, shortcut| item.child(ui::kbd(shortcut)))
    }

    pub(crate) fn context_menu_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(menu) = self.context_menu.clone() else {
            return div().id("context-empty");
        };
        let mut panel = div()
            .id("context-panel")
            .absolute()
            .left(px(menu.x))
            .top(px(menu.y))
            .w(px(224.))
            .p_1()
            .rounded(px(theme::RADIUS_LG))
            .border_1()
            .border_color(rgba(theme::BORDER_STRONG))
            .bg(rgb(theme::POPOVER))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap_0p5()
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()));

        if menu.has_target {
            panel = panel
                .child(self.context_item(
                    "Open",
                    icons::EXTERNAL_LINK,
                    ContextAction::Open,
                    Some("enter"),
                    cx,
                ))
                .child(self.context_item(
                    "Open in new tab",
                    icons::PLUS,
                    ContextAction::NewTab,
                    Some("Ctrl T"),
                    cx,
                ))
                .child(self.context_item(
                    "Open containing folder",
                    icons::FOLDER_OPEN,
                    ContextAction::ContainingFolder,
                    None,
                    cx,
                ))
                .child(self.context_item(
                    "Open with\u{2026}",
                    icons::APP_WINDOW,
                    ContextAction::OpenWith,
                    None,
                    cx,
                ))
                .child(self.context_item(
                    "Quick look",
                    icons::EYE,
                    ContextAction::QuickLook,
                    Some("space"),
                    cx,
                ))
                .child(menu_divider())
                .child(self.context_item(
                    "Rename",
                    icons::PENCIL,
                    ContextAction::Rename,
                    Some("F2"),
                    cx,
                ))
                .child(self.context_item(
                    "Copy",
                    icons::COPY,
                    ContextAction::Copy,
                    Some("Ctrl C"),
                    cx,
                ))
                .child(self.context_item(
                    "Cut",
                    icons::SCISSORS,
                    ContextAction::Cut,
                    Some("Ctrl X"),
                    cx,
                ))
                .child(self.context_item(
                    "Move to Recycle Bin",
                    icons::TRASH_2,
                    ContextAction::Delete,
                    Some("Del"),
                    cx,
                ))
                .child(menu_divider())
                .child(self.context_item(
                    "Copy path",
                    icons::COPY,
                    ContextAction::CopyPath,
                    None,
                    cx,
                ))
                .child(self.context_item(
                    "Properties",
                    icons::INFO,
                    ContextAction::Properties,
                    None,
                    cx,
                ))
                .child(self.context_item(
                    "Reveal in Explorer",
                    icons::FOLDER_SEARCH,
                    ContextAction::Reveal,
                    None,
                    cx,
                ));
        } else {
            panel = panel
                .child(self.context_item(
                    "New folder",
                    icons::PLUS,
                    ContextAction::NewFolder,
                    Some("Ctrl Shift N"),
                    cx,
                ))
                .child(self.context_item(
                    "Paste",
                    icons::CORNER_DOWN_LEFT,
                    ContextAction::Paste,
                    Some("Ctrl V"),
                    cx,
                ))
                .child(menu_divider())
                .child(self.context_item(
                    "Open terminal here",
                    icons::TERMINAL,
                    ContextAction::Terminal,
                    Some("Ctrl Shift T"),
                    cx,
                ))
                .child(self.context_item(
                    "Refresh",
                    icons::ROTATE_CW,
                    ContextAction::Refresh,
                    Some("F5"),
                    cx,
                ));
        }

        div()
            .id("context-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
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
            .child(panel)
    }
}

fn open_with(path: &str) {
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
