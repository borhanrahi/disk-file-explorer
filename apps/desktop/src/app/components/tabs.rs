//! Tab actions: pinning, naming, duplicating, detached windows and the
//! right-click menu attached to a tab.

use gpui::{
    Bounds, ClickEvent, Context, Div, MouseButton, MouseDownEvent, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, TitlebarOptions, WindowBounds, WindowOptions, anchored,
    div, point, prelude::*, px, rgb, rgba, size,
};

use crate::app::{ExplorerApp, TabMenuState};
use crate::icons;
use crate::state::Tab;
use crate::theme;

impl ExplorerApp {
    /// Pin or unpin a tab; pinned tabs sort to the front.
    pub(crate) fn toggle_pin_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        {
            let pane = self.pane_mut();
            if index >= pane.tabs.len() {
                return;
            }
            pane.tabs[index].pinned = !pane.tabs[index].pinned;
            let active = pane.active;
            let mut order: Vec<usize> = (0..pane.tabs.len()).collect();
            order.sort_by_key(|&slot| !pane.tabs[slot].pinned);
            let tabs: Vec<Tab> = order.iter().map(|&slot| pane.tabs[slot].clone()).collect();
            pane.active = order.iter().position(|&slot| slot == active).unwrap_or(0);
            pane.tabs = tabs;
        }
        self.sync_page_from_active_tab(cx);
        self.refresh_visible();
        self.save_session();
        cx.notify();
    }

    pub(crate) fn begin_tab_rename(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.pane().tabs.get(index) else {
            return;
        };
        self.tab_name_edit = Some((index, tab.display_title()));
        self.sort_menu_open = false;
        self.view_menu_open = false;
        cx.notify();
    }

    pub(crate) fn commit_tab_rename(&mut self, cx: &mut Context<Self>) {
        let Some((index, draft)) = self.tab_name_edit.take() else {
            return;
        };
        let name = draft.trim().to_string();
        if let Some(tab) = self.pane_mut().tabs.get_mut(index) {
            let folder = tab.title.clone();
            tab.name = if name.is_empty() || name == folder {
                None
            } else {
                Some(name)
            };
        }
        self.save_session();
        cx.notify();
    }

    pub(crate) fn duplicate_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(source) = self.pane().tabs.get(index) else {
            return;
        };
        let path = source.current_path().to_string();
        let pinned = source.pinned;
        let page = source.page;
        let mut tab = Tab::new(path);
        tab.pinned = pinned;
        tab.page = page;
        let _ = tab.load();
        let pane = self.pane_mut();
        pane.tabs.insert(index + 1, tab);
        pane.active = index + 1;
        pane.scroll = gpui::UniformListScrollHandle::new();
        pane.selection.clear();
        pane.anchor = None;
        self.refresh_visible();
        self.sync_page_from_active_tab(cx);
        self.save_session();
        cx.notify();
    }

    /// Close every tab except the pinned ones and the chosen one.
    pub(crate) fn close_other_tabs(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.pane().tabs.len() {
            return;
        }
        // The chosen tab is tracked by its original position: two tabs can
        // show the same folder and share a name, so matching on those picked
        // the wrong one.
        let mut keep: Vec<Tab> = Vec::new();
        let mut active_position = 0;
        for (slot, tab) in self.pane().tabs.iter().enumerate() {
            if slot == index {
                active_position = keep.len();
                keep.push(tab.clone());
            } else if tab.pinned {
                keep.push(tab.clone());
            }
        }
        if keep.is_empty() {
            return;
        }
        let pane = self.pane_mut();
        pane.tabs = keep;
        pane.active = active_position;
        pane.scroll = gpui::UniformListScrollHandle::new();
        pane.selection.clear();
        pane.anchor = None;
        self.refresh_visible();
        self.sync_page_from_active_tab(cx);
        self.save_session();
        cx.notify();
    }

    /// Open `path` in a second window of this app.
    pub(crate) fn open_new_window_at(&mut self, path: String, cx: &mut Context<Self>) {
        let bounds = Bounds::centered(None, size(px(1200.), px(800.)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("RustEx".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| ExplorerApp::new_window(window, cx, path.clone())),
        );
        if opened.is_err() {
            self.notice = Some("Could not open a new window".to_string());
        }
    }

    /// Move a tab into its own window, closing it here when another tab stays.
    pub(crate) fn move_tab_to_new_window(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.pane().tabs.get(index) else {
            return;
        };
        let path = tab.current_path().to_string();
        let last = self.pane().tabs.len() <= 1;
        self.open_new_window_at(path, cx);
        if !last {
            self.close_tab(index, cx);
        }
        self.notice = Some("Opened the tab in a new window".to_string());
        cx.notify();
    }

    /// Called while the pointer moves during a possible tab drag. Dragging a
    /// tab well below the strip detaches it into its own window.
    pub(crate) fn on_tab_drag_move(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        let Some(drag) = self.tab_drag.as_mut() else {
            return;
        };
        drag.pointer = (x, y);
        let out = y > theme::TAB_STRIP_H + 48. || (x - drag.start.0).abs() > 420.;
        if !out {
            cx.notify();
            return;
        }
        let Some(drag) = self.tab_drag.take() else {
            return;
        };
        self.tab_drag_guard = Some(std::time::Instant::now());
        self.move_tab_to_new_window(drag.index, cx);
    }

    pub(crate) fn finish_tab_drag(&mut self, cx: &mut Context<Self>) {
        if self.tab_drag.take().is_some() {
            cx.notify();
        }
    }

    fn tab_menu_item(
        &mut self,
        id: &'static str,
        label: &'static str,
        icon: &'static [u8],
        action: TabAction,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(id)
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
                this.run_tab_action(action, cx);
            }))
            .child(icons::icon(icon, 14., theme::muted()))
            .child(label)
    }

    fn run_tab_action(&mut self, action: TabAction, cx: &mut Context<Self>) {
        let Some(menu) = self.tab_menu.take() else {
            return;
        };
        match action {
            TabAction::Pin => self.toggle_pin_tab(menu.index, cx),
            TabAction::Rename => self.begin_tab_rename(menu.index, cx),
            TabAction::Duplicate => self.duplicate_tab(menu.index, cx),
            TabAction::NewWindow => self.move_tab_to_new_window(menu.index, cx),
            TabAction::Close => self.close_tab(menu.index, cx),
            TabAction::CloseOthers => self.close_other_tabs(menu.index, cx),
            TabAction::SaveSession => {
                self.sessions_open = true;
                self.session_name.clear();
            }
        }
        cx.notify();
    }

    pub(crate) fn tab_menu_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(menu) = self.tab_menu else {
            return div().id("tab-menu-empty");
        };
        let pinned = self
            .pane()
            .tabs
            .get(menu.index)
            .map(|tab| tab.pinned)
            .unwrap_or(false);
        let panel = div()
            .id("tab-menu-panel")
            .w(px(210.))
            .p_1()
            .rounded(px(theme::RADIUS_LG))
            .border_1()
            .border_color(rgba(theme::border_strong()))
            .bg(rgb(theme::popover()))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap_0p5()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.tab_menu = None;
                    cx.notify();
                }),
            )
            .child(self.tab_menu_item(
                "tab-pin",
                if pinned { "Unpin tab" } else { "Pin tab" },
                icons::PIN,
                TabAction::Pin,
                cx,
            ))
            .child(self.tab_menu_item(
                "tab-rename",
                "Rename tab",
                icons::PENCIL,
                TabAction::Rename,
                cx,
            ))
            .child(self.tab_menu_item(
                "tab-duplicate",
                "Duplicate tab",
                icons::COPY,
                TabAction::Duplicate,
                cx,
            ))
            .child(self.tab_menu_item(
                "tab-window",
                "Move to new window",
                icons::APP_WINDOW,
                TabAction::NewWindow,
                cx,
            ))
            .child(div().my_1().h(px(1.)).bg(rgba(theme::border_soft())))
            .child(self.tab_menu_item(
                "tab-close",
                "Close tab",
                icons::X,
                TabAction::Close,
                cx,
            ))
            .child(self.tab_menu_item(
                "tab-close-others",
                "Close other tabs",
                icons::X,
                TabAction::CloseOthers,
                cx,
            ))
            .child(div().my_1().h(px(1.)).bg(rgba(theme::border_soft())))
            .child(self.tab_menu_item(
                "tab-save-session",
                "Save session…",
                icons::ARCHIVE,
                TabAction::SaveSession,
                cx,
            ));

        div()
            .id("tab-menu-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.tab_menu = None;
                cx.notify();
            }))
            .child(
                anchored()
                    .position(point(px(menu.x), px(menu.y)))
                    .snap_to_window()
                    .child(panel),
            )
    }
}

#[derive(Clone, Copy)]
enum TabAction {
    Pin,
    Rename,
    Duplicate,
    NewWindow,
    Close,
    CloseOthers,
    SaveSession,
}

/// Kept here so the drag ghost can reuse it.
pub(crate) fn tab_menu_state(x: f32, y: f32, index: usize) -> TabMenuState {
    TabMenuState { x, y, index }
}
