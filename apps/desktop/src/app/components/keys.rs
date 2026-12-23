//! Keyboard routing for the shell, edit fields, palette and uninstaller.

use gpui::{Context, KeyDownEvent, Window};

use crate::app::media_engine;
use crate::app::{AppChip, AppPage, ExplorerApp};

impl ExplorerApp {
    pub(crate) fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let key = keystroke.key.as_str();
        let modifiers = keystroke.modifiers;
        let mod_key = modifiers.control || modifiers.platform;
        let typed = keystroke.key_char.clone();

        if self.scan_open {
            if key == "escape" {
                self.close_disk_usage(cx);
            }
            return;
        }

        if self.language_picker.is_some() {
            match key {
                "escape" => self.language_picker = None,
                "enter" => self.pick_active_language(cx),
                "up" => self.move_language_pick(-1),
                "down" => self.move_language_pick(1),
                "backspace" => {
                    if let Some(picker) = self.language_picker.as_mut() {
                        picker.query.pop();
                        picker.active = 0;
                    }
                }
                _ => {
                    if !mod_key {
                        if let Some(ch) = typed {
                            if let Some(picker) = self.language_picker.as_mut() {
                                picker.query.push_str(&ch);
                                picker.active = 0;
                            }
                        }
                    }
                }
            }
            cx.notify();
            return;
        }

        if self.install_monitor_pick.is_some()
            && !self.pane().path_editing
            && !self.pane().filter_editing
            && self.name_edit.is_none()
        {
            if key == "escape" {
                self.cancel_install_monitor_pick(cx);
                return;
            }
            if matches!(key, "delete" | "f2" | "space") {
                return;
            }
        }

        if self.recycle_confirm.is_some() {
            match key {
                "escape" => self.dismiss_recycle_confirm(cx),
                "enter" => self.confirm_recycle(cx),
                _ => {}
            }
            return;
        }

        if self.install_monitor_open {
            if self.install_monitor_starting {
                return;
            }
            match key {
                "escape" => {
                    self.close_install_monitor(cx);
                    return;
                }
                "enter" => {
                    if !self.monitor_status.state.is_running() {
                        self.start_monitored_install(cx);
                    }
                    return;
                }
                "backspace" => {
                    if !self.monitor_status.state.is_running() {
                        self.install_monitor_installer.pop();
                    }
                }
                _ => {
                    if !mod_key && !self.monitor_status.state.is_running() {
                        if let Some(ch) = typed {
                            self.install_monitor_installer.push_str(&ch);
                        }
                    }
                }
            }
            cx.notify();
            return;
        }

        if self.remote_ask.is_some() {
            match key {
                "escape" => self.dismiss_remote_ask(cx),
                "enter" => self.submit_remote_ask(cx),
                "backspace" => {
                    if let Some(ask) = &mut self.remote_ask {
                        ask.draft.pop();
                    }
                }
                _ => {
                    if !mod_key {
                        if let Some(ch) = typed {
                            if let Some(ask) = &mut self.remote_ask {
                                ask.draft.push_str(&ch);
                            }
                        }
                    }
                }
            }
            cx.notify();
            return;
        }

        if self.remote_connect.is_some() {
            match key {
                "escape" => self.dismiss_remote_connect(cx),
                "enter" => self.submit_remote_connect(cx),
                "backspace" => {
                    if let Some(draft) = &mut self.remote_connect {
                        draft.pop();
                    }
                }
                _ => {
                    if !mod_key {
                        if let Some(ch) = typed {
                            if let Some(draft) = &mut self.remote_connect {
                                draft.push_str(&ch);
                            }
                        }
                    }
                }
            }
            cx.notify();
            return;
        }

        if self.context_menu.is_some() && key == "escape" {
            self.context_menu = None;
            cx.notify();
            return;
        }

        if self
            .media
            .as_ref()
            .is_some_and(|media| media.track_menu.is_some())
            && key == "escape"
        {
            self.close_track_menu(cx);
            return;
        }

        if self.bulk_rename.is_some() {
            if self.bulk_rename_key(key, typed.as_deref(), mod_key, cx) {
                return;
            }
        }

        if self.organizer.is_some() {
            if self.organizer_key(key, typed.as_deref(), mod_key, modifiers.shift, cx) {
                return;
            }
        }

        if self.convert.is_some() {
            if key == "escape" {
                let running = self.convert.as_ref().is_some_and(|state| state.running);
                if running {
                    if let Some(cancel) =
                        self.convert.as_ref().and_then(|state| state.cancel.clone())
                    {
                        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                } else {
                    self.convert = None;
                }
                cx.notify();
            }
            return;
        }

        if self.quick_search_open() {
            if self.quick_search_key(key, typed.as_deref(), mod_key, cx) {
                return;
            }
        }

        if self.sessions_open {
            match key {
                "escape" => {
                    self.sessions_open = false;
                    self.session_name.clear();
                }
                "enter" => self.save_named_session(cx),
                "backspace" => {
                    self.session_name.pop();
                }
                _ => {
                    if !mod_key {
                        if let Some(ch) = typed {
                            self.session_name.push_str(&ch);
                        }
                    }
                }
            }
            cx.notify();
            return;
        }

        if self.tab_name_edit.is_some() {
            match key {
                "escape" => self.tab_name_edit = None,
                "enter" => {
                    self.commit_tab_rename(cx);
                    return;
                }
                "backspace" => {
                    if let Some((_, draft)) = &mut self.tab_name_edit {
                        draft.pop();
                    }
                }
                _ => {
                    if !mod_key {
                        if let Some(ch) = typed {
                            if let Some((_, draft)) = &mut self.tab_name_edit {
                                draft.push_str(&ch);
                            }
                        }
                    }
                }
            }
            cx.notify();
            return;
        }

        if self.tab_menu.is_some() && key == "escape" {
            self.tab_menu = None;
            cx.notify();
            return;
        }

        if self.page == AppPage::DiskAnalyzer && self.tree_filter_editing {
            match key {
                "escape" => {
                    if self.tree_filter.is_empty() {
                        self.tree_filter_editing = false;
                    } else {
                        self.tree_filter.clear();
                    }
                }
                "enter" => self.tree_filter_editing = false,
                "backspace" => {
                    self.tree_filter.pop();
                }
                _ => {
                    if !mod_key {
                        if let Some(ch) = typed {
                            self.tree_filter.push_str(&ch);
                        }
                    }
                }
            }
            self.tree_page = 0;
            cx.notify();
            return;
        }

        if matches!(self.page, AppPage::DiskAnalyzer | AppPage::Storage) {
            if self.page == AppPage::DiskAnalyzer && mod_key && key == "f" {
                self.tree_filter_editing = true;
                cx.notify();
                return;
            }
            if key == "escape" {
                if self.page == AppPage::DiskAnalyzer && !self.tree_filter.is_empty() {
                    self.tree_filter.clear();
                    cx.notify();
                } else {
                    self.set_page(AppPage::Explorer, cx);
                }
            }
            return;
        }

        if self.page == AppPage::Media {
            match key {
                "space" | "enter" => self.media_toggle_play(cx),
                "left" => self.media_seek_by(-self.settings.player.wheel_step(), cx),
                "right" => self.media_seek_by(self.settings.player.wheel_step(), cx),
                "up" => {
                    self.settings.player.muted = false;
                    self.settings.player.volume =
                        (self.settings.player.volume + 0.1).clamp(0.0, 1.0);
                    media_engine::set_sound(
                        self.settings.player.volume,
                        self.settings.player.muted,
                    );
                    dfe_vfs::settings::save(&self.settings);
                    cx.notify();
                }
                "down" => {
                    self.settings.player.volume =
                        (self.settings.player.volume - 0.1).clamp(0.0, 1.0);
                    media_engine::set_sound(
                        self.settings.player.volume,
                        self.settings.player.muted,
                    );
                    dfe_vfs::settings::save(&self.settings);
                    cx.notify();
                }
                "p" => self.media_enter_pip(cx),
                "f" => self.toggle_media_fullscreen(cx),
                "escape" => {
                    let fullscreen = self.media.as_ref().is_some_and(|media| media.fullscreen);
                    if fullscreen {
                        self.toggle_media_fullscreen(cx);
                    } else {
                        self.set_page(AppPage::Explorer, cx);
                    }
                }
                _ => {}
            }
            return;
        }

        if self.quick_look.is_some() {
            match key {
                "escape" | "space" => self.close_quick_look(cx),
                "left" | "pageup" => self.quick_look_turn_page(-1, cx),
                "right" | "pagedown" => self.quick_look_turn_page(1, cx),
                "+" | "=" | "add" => self.quick_look_zoom(1.25, cx),
                "-" | "_" | "subtract" => self.quick_look_zoom(1.0 / 1.25, cx),
                "0" => self.quick_look_reset_zoom(cx),
                _ => {}
            }
            return;
        }

        if self.context_menu.is_some() {
            if key == "escape" {
                self.context_menu = None;
                cx.notify();
            }
            return;
        }

        if self.palette_open {
            match key {
                "escape" => {
                    self.palette_open = false;
                    self.palette_query.clear();
                }
                "up" => self.palette_active = self.palette_active.saturating_sub(1),
                "down" => {
                    let count = self.filtered_palette().len();
                    self.palette_active = (self.palette_active + 1).min(count.saturating_sub(1));
                }
                "enter" => {
                    self.run_palette(cx);
                    return;
                }
                "backspace" => {
                    self.palette_query.pop();
                    self.palette_active = 0;
                }
                _ => {
                    if !mod_key {
                        if let Some(ch) = typed {
                            self.palette_query.push_str(&ch);
                            self.palette_active = 0;
                        }
                    }
                }
            }
            cx.notify();
            return;
        }

        if self.sort_menu_open {
            if key == "escape" {
                self.sort_menu_open = false;
                cx.notify();
            }
            return;
        }

        if self.view_menu_open {
            if key == "escape" {
                self.view_menu_open = false;
                self.view_group_open = false;
                cx.notify();
            }
            return;
        }

        // The terminal page owns every key from here on: typing must never
        // reach the file shortcuts underneath.
        if self.page == AppPage::Terminal {
            self.terminal_key(key, typed.as_deref(), mod_key, cx);
            return;
        }

        if self.name_edit.is_some() {
            match key {
                "escape" => self.name_edit = None,
                "enter" => {
                    self.commit_name_edit(cx);
                    return;
                }
                "backspace" => {
                    if let Some(edit) = &mut self.name_edit {
                        edit.draft.pop();
                    }
                }
                _ => {
                    if !mod_key {
                        if let Some(ch) = typed {
                            if let Some(edit) = &mut self.name_edit {
                                edit.draft.push_str(&ch);
                            }
                        }
                    }
                }
            }
            cx.notify();
            return;
        }

        if self.apps_filter_editing {
            match key {
                "escape" => {
                    if self.apps_filter.is_empty() {
                        self.apps_filter_editing = false;
                    } else {
                        self.apps_filter.clear();
                    }
                }
                "enter" => self.apps_filter_editing = false,
                "backspace" => {
                    self.apps_filter.pop();
                }
                _ => {
                    if !mod_key {
                        if let Some(ch) = typed {
                            self.apps_filter.push_str(&ch);
                        }
                    }
                }
            }
            cx.notify();
            return;
        }

        if self.pane().path_editing {
            match key {
                "escape" => {
                    let pane = self.pane_mut();
                    pane.path_editing = false;
                    pane.path_selected = false;
                }
                "enter" => {
                    self.commit_path(cx);
                    return;
                }
                "backspace" | "delete" => {
                    let pane = self.pane_mut();
                    if pane.path_selected {
                        pane.path_draft.clear();
                    } else if key == "backspace" {
                        pane.path_draft.pop();
                    }
                    pane.path_selected = false;
                }
                _ if mod_key => match key {
                    // The full path is selected when the field opens, like the
                    // Windows Explorer address bar: Ctrl+C copies it, Ctrl+A
                    // selects it again, Ctrl+V pastes a path to go to.
                    "a" => self.pane_mut().path_selected = true,
                    "c" => {
                        let draft = self.pane().path_draft.clone();
                        self.copy_path(draft, cx);
                        return;
                    }
                    "v" => {
                        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                            let cleaned = text.trim().trim_matches('"').replace(['\r', '\n'], "");
                            let pane = self.pane_mut();
                            if pane.path_selected {
                                pane.path_draft.clear();
                            }
                            pane.path_draft.push_str(&cleaned);
                            pane.path_selected = false;
                        }
                    }
                    _ => {}
                },
                _ => {
                    if !mod_key {
                        if let Some(ch) = typed {
                            let pane = self.pane_mut();
                            if pane.path_selected {
                                pane.path_draft.clear();
                                pane.path_selected = false;
                            }
                            pane.path_draft.push_str(&ch);
                        }
                    }
                }
            }
            cx.notify();
            return;
        }

        if self.pane().filter_editing {
            match key {
                "escape" => {
                    if self.pane_mut().filter.is_empty() {
                        self.pane_mut().filter_editing = false;
                    } else {
                        self.pane_mut().filter.clear();
                        self.refresh_visible();
                    }
                }
                "enter" => self.pane_mut().filter_editing = false,
                "backspace" => {
                    self.pane_mut().filter.pop();
                    self.refresh_visible();
                }
                _ => {
                    if !mod_key {
                        if let Some(ch) = typed {
                            self.pane_mut().filter.push_str(&ch);
                            self.refresh_visible();
                        }
                    }
                }
            }
            cx.notify();
            return;
        }

        if modifiers.alt && key == "space" {
            self.open_quick_search(cx);
            return;
        }

        if mod_key {
            if self.install_monitor_pick.is_some() && key != "l" {
                return;
            }
            match key {
                "n" if modifiers.shift => self.new_folder(cx),
                "t" if modifiers.shift => self.open_terminal(cx),
                "d" if modifiers.shift => self.open_disk_usage(cx),
                "u" if modifiers.shift => self.open_uninstaller(cx),
                "j" if modifiers.shift => self.open_junk_cleaner(cx),
                "b" if modifiers.shift => self.toggle_split(cx),
                "e" if modifiers.shift => self.toggle_preview(cx),
                "s" if modifiers.shift => {
                    self.sessions_open = !self.sessions_open;
                    self.session_name.clear();
                    cx.notify();
                    return;
                }
                "a" if modifiers.shift => self.shelf_add_selection(cx),
                "f" if modifiers.shift => {
                    self.open_quick_search(cx);
                    return;
                }
                "o" if modifiers.shift => {
                    let path = self.current_path();
                    self.open_new_window_at(path, cx);
                    return;
                }
                "c" if modifiers.shift => {
                    let path = self.current_path();
                    self.copy_path(path, cx);
                }
                "c" => self.copy_selection(false, cx),
                "x" => self.copy_selection(true, cx),
                "v" => self.paste(cx),
                "z" => self.undo_file_batch(cx),
                "y" => self.redo_file_batch(cx),
                "k" => {
                    self.palette_open = true;
                    self.palette_query.clear();
                    self.palette_active = 0;
                }
                "t" => self.new_tab(cx),
                "tab" => self.cycle_tab(if modifiers.shift { -1 } else { 1 }, cx),
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" => {
                    if let Ok(number) = key.parse::<usize>() {
                        let index = if number == 9 {
                            self.pane().tabs.len().saturating_sub(1)
                        } else {
                            number - 1
                        };
                        self.activate_tab(index, cx);
                    }
                }
                "w" => self.close_tab(self.pane().active, cx),
                "a" => self.select_all(cx),
                "l" => self.begin_path_edit(cx),
                "f" => {
                    self.pane_mut().filter_editing = true;
                    cx.notify();
                }
                _ => {}
            }
            return;
        }

        if self.page == AppPage::Uninstaller {
            match key {
                "up" => self.move_app_selection(-1, cx),
                "down" => self.move_app_selection(1, cx),
                "escape" => {
                    self.apps_filter.clear();
                    self.apps_filter_editing = false;
                    self.apps_chip = AppChip::All;
                    cx.notify();
                }
                _ => {}
            }
            return;
        }

        match key {
            "up" if modifiers.alt => self.up(cx),
            "left" if modifiers.alt => self.back(cx),
            "right" if modifiers.alt => self.forward(cx),
            "up" => self.move_selection(-1, cx),
            "down" => self.move_selection(1, cx),
            "pageup" => self.move_selection(-10, cx),
            "pagedown" => self.move_selection(10, cx),
            "home" => self.select_edge(true, cx),
            "end" => self.select_edge(false, cx),
            "backspace" => self.up(cx),
            "space" => self.open_quick_look(cx),
            "enter" if modifiers.alt => self.open_selected_properties(cx),
            "f10" if modifiers.shift => {
                let paths: Vec<String> = if self.pane().selection.is_empty() {
                    vec![self.current_path()]
                } else {
                    self.pane().selection.clone()
                };
                if let Some(hwnd) = crate::app::components::media::window_hwnd(window) {
                    dfe_vfs::shell::show_shell_context_menu(hwnd, -1, -1, &paths);
                    self.refresh(cx);
                }
            }
            "enter" => self.open_selected(cx),
            "escape" => {
                self.clear_selection();
                cx.notify();
            }
            "f2" => self.begin_rename(cx),
            "f5" => self.refresh(cx),
            "delete" => self.delete_selected(cx),
            _ => {
                if !mod_key {
                    if let Some(ch) = typed {
                        if ch
                            .chars()
                            .next()
                            .map(|c| c.is_alphanumeric())
                            .unwrap_or(false)
                        {
                            self.jump_to_letter(&ch, cx);
                        }
                    }
                }
            }
        }
    }
}
