//! The commands the palette can run.

use gpui::Context;

use crate::app::{AppPage, ExplorerApp, PaletteCommand, PaletteItem};
use crate::icons;
use crate::state::ViewMode;
use crate::ui;

impl ExplorerApp {
    pub(crate) fn palette_items(&self) -> Vec<PaletteItem> {
        let mut items = Vec::new();
        for location in &self.locations {
            items.push(PaletteItem {
                label: location.label.clone(),
                hint: location.path.clone(),
                icon: ui::location_icon(&location.id),
                command: PaletteCommand::Navigate(location.path.clone()),
            });
        }
        for drive in &self.drives {
            let label = match &drive.label {
                Some(label) => format!("{} · {}", drive.name, label),
                None => drive.name.clone(),
            };
            items.push(PaletteItem {
                label,
                hint: drive.mount_point.clone(),
                icon: icons::HARD_DRIVE,
                command: PaletteCommand::Navigate(drive.mount_point.clone()),
            });
        }
        for host in &self.network_hosts {
            let target = format!(r"\\{}", host.name);
            items.push(PaletteItem {
                label: host.name.clone(),
                hint: host.comment.clone(),
                icon: icons::EXTERNAL_LINK,
                command: PaletteCommand::Navigate(target),
            });
        }
        items.push(PaletteItem {
            label: "New tab".into(),
            hint: "Ctrl T".into(),
            icon: icons::PLUS,
            command: PaletteCommand::NewTab,
        });
        items.push(PaletteItem {
            label: "Close tab".into(),
            hint: "Ctrl W".into(),
            icon: icons::X,
            command: PaletteCommand::CloseTab,
        });
        items.push(PaletteItem {
            label: "Refresh folder".into(),
            hint: "F5".into(),
            icon: icons::ROTATE_CW,
            command: PaletteCommand::Refresh,
        });
        if self.recycle_view() {
            items.push(PaletteItem {
                label: "Restore selected".into(),
                hint: "Enter".into(),
                icon: icons::ROTATE_CW,
                command: PaletteCommand::Restore,
            });
            items.push(PaletteItem {
                label: "Empty Recycle Bin".into(),
                hint: String::new(),
                icon: icons::TRASH_2,
                command: PaletteCommand::EmptyRecycle,
            });
        } else {
            items.push(PaletteItem {
                label: "Rename selected".into(),
                hint: "F2".into(),
                icon: icons::PENCIL,
                command: PaletteCommand::Rename,
            });
            items.push(PaletteItem {
                label: "New folder".into(),
                hint: "Ctrl Shift N".into(),
                icon: icons::PLUS,
                command: PaletteCommand::NewFolder,
            });
            items.push(PaletteItem {
                label: "New text file".into(),
                hint: String::new(),
                icon: icons::FILE_TEXT,
                command: PaletteCommand::NewFile,
            });
        }
        items.push(PaletteItem {
            label: if self.recycle_view() {
                "Delete permanently".into()
            } else {
                "Move to Recycle Bin".into()
            },
            hint: "Del".into(),
            icon: icons::TRASH_2,
            command: PaletteCommand::Delete,
        });
        items.push(PaletteItem {
            label: "Copy selected".into(),
            hint: "Ctrl C".into(),
            icon: icons::COPY,
            command: PaletteCommand::Copy,
        });
        items.push(PaletteItem {
            label: "Cut selected".into(),
            hint: "Ctrl X".into(),
            icon: icons::SCISSORS,
            command: PaletteCommand::Cut,
        });
        items.push(PaletteItem {
            label: "Paste here".into(),
            hint: "Ctrl V".into(),
            icon: icons::CORNER_DOWN_LEFT,
            command: PaletteCommand::Paste,
        });
        items.push(PaletteItem {
            label: "Quick look".into(),
            hint: "Space".into(),
            icon: icons::EYE,
            command: PaletteCommand::QuickLook,
        });
        items.push(PaletteItem {
            label: "Open terminal here".into(),
            hint: "Ctrl Shift T".into(),
            icon: icons::TERMINAL,
            command: PaletteCommand::Terminal,
        });
        items.push(PaletteItem {
            label: "Analyze disk usage".into(),
            hint: "Ctrl Shift D".into(),
            icon: icons::HARD_DRIVE,
            command: PaletteCommand::DiskUsage,
        });
        items.push(PaletteItem {
            label: "Open uninstaller".into(),
            hint: "Ctrl Shift U".into(),
            icon: icons::PACKAGE,
            command: PaletteCommand::Uninstaller,
        });
        items.push(PaletteItem {
            label: if self.pane().show_hidden {
                "Hide hidden files".into()
            } else {
                "Show hidden files".into()
            },
            hint: String::new(),
            icon: if self.pane().show_hidden {
                icons::EYE
            } else {
                icons::EYE_OFF
            },
            command: PaletteCommand::ToggleHidden,
        });
        items.push(PaletteItem {
            label: format!("Switch view (now {})", self.pane().view.label()).into(),
            hint: "Details, List, Grid, Columns, Photos".into(),
            icon: ui::view_icon(self.pane().view),
            command: PaletteCommand::ToggleView,
        });
        items.push(PaletteItem {
            label: if self.details_open {
                "Hide details panel".into()
            } else {
                "Show details panel".into()
            },
            hint: String::new(),
            icon: icons::PANEL_RIGHT,
            command: PaletteCommand::ToggleDetails,
        });
        items.push(PaletteItem {
            label: if self.panes.len() > 1 {
                "Close the second pane".into()
            } else {
                "Split into two panes".into()
            },
            hint: "Ctrl Shift B".into(),
            icon: icons::PANEL_RIGHT,
            command: PaletteCommand::ToggleSplit,
        });
        items.push(PaletteItem {
            label: "Compare panes".into(),
            hint: "Left folder versus right folder".into(),
            icon: icons::LIST,
            command: PaletteCommand::ComparePanes,
        });
        items.push(PaletteItem {
            label: if self.preview_open {
                "Hide preview pane".into()
            } else {
                "Show preview pane".into()
            },
            hint: "Ctrl Shift E".into(),
            icon: icons::EYE,
            command: PaletteCommand::TogglePreview,
        });
        items.push(PaletteItem {
            label: "Saved sessions".into(),
            hint: "Ctrl Shift S".into(),
            icon: icons::ARCHIVE,
            command: PaletteCommand::Sessions,
        });
        items.push(PaletteItem {
            label: "Open this folder in a new window".into(),
            hint: "Ctrl Shift O".into(),
            icon: icons::APP_WINDOW,
            command: PaletteCommand::NewWindow,
        });
        items.push(PaletteItem {
            label: "Pin or unpin this tab".into(),
            hint: String::new(),
            icon: icons::PIN,
            command: PaletteCommand::PinTab,
        });
        items.push(PaletteItem {
            label: "Rename this tab".into(),
            hint: String::new(),
            icon: icons::PENCIL,
            command: PaletteCommand::RenameTab,
        });
        items.push(PaletteItem {
            label: "Connect to FTP or SFTP…".into(),
            hint: "ftp:// or sftp://".into(),
            icon: icons::EXTERNAL_LINK,
            command: PaletteCommand::ConnectRemote,
        });
        items.push(PaletteItem {
            label: "Quick search\u{2026}".into(),
            hint: "Alt Space - files, apps, settings".into(),
            icon: icons::SEARCH,
            command: PaletteCommand::QuickSearch,
        });
        items.push(PaletteItem {
            label: "Convert selected\u{2026}".into(),
            hint: "Pictures, tables, documents, archives, media".into(),
            icon: icons::ROTATE_CW,
            command: PaletteCommand::Convert,
        });
        items.push(PaletteItem {
            label: "Organize this folder\u{2026}".into(),
            hint: "Rules, preview, undo".into(),
            icon: icons::LIST,
            command: PaletteCommand::Organize,
        });
        items.push(PaletteItem {
            label: "Add selection to the Shelf".into(),
            hint: "Ctrl Shift A".into(),
            icon: icons::ARCHIVE,
            command: PaletteCommand::AddToShelf,
        });
        items.push(PaletteItem {
            label: if self.shelf_open {
                "Hide the Shelf".into()
            } else {
                "Show the Shelf".into()
            },
            hint: format!("{} item(s)", self.settings.shelf.len()),
            icon: icons::ARCHIVE,
            command: PaletteCommand::ToggleShelf,
        });
        items.push(PaletteItem {
            label: "Clear the Shelf".into(),
            hint: String::new(),
            icon: icons::X,
            command: PaletteCommand::ClearShelf,
        });
        items.push(PaletteItem {
            label: "Edit path".into(),
            hint: "Ctrl L".into(),
            icon: icons::PENCIL,
            command: PaletteCommand::EditPath,
        });
        items.push(PaletteItem {
            label: "Copy current path".into(),
            hint: self.current_path(),
            icon: icons::COPY,
            command: PaletteCommand::CopyPath,
        });
        items
    }

    pub(crate) fn filtered_palette(&self) -> Vec<PaletteItem> {
        let query = self.palette_query.trim().to_lowercase();
        self.palette_items()
            .into_iter()
            .filter(|item| {
                query.is_empty()
                    || format!("{} {}", item.label, item.hint)
                        .to_lowercase()
                        .contains(&query)
            })
            .collect()
    }

    pub(crate) fn run_palette(&mut self, cx: &mut Context<Self>) {
        let items = self.filtered_palette();
        if let Some(item) = items.get(self.palette_active).cloned() {
            match item.command {
                PaletteCommand::Navigate(path) => {
                    self.set_page(AppPage::Explorer, cx);
                    self.navigate(path, cx);
                }
                PaletteCommand::NewTab => self.new_tab(cx),
                PaletteCommand::CloseTab => self.close_tab(self.pane().active, cx),
                PaletteCommand::Refresh => self.refresh(cx),
                PaletteCommand::ToggleHidden => {
                    let hidden = self.pane().show_hidden;
                    self.pane_mut().show_hidden = !hidden;
                    self.refresh_visible();
                    self.remember_layout();
                }
                PaletteCommand::ToggleView => {
                    let current = self.pane().view;
                    let next = ViewMode::ALL
                        .iter()
                        .cycle()
                        .skip_while(|view| **view != current)
                        .nth(1)
                        .copied()
                        .unwrap_or(ViewMode::Details);
                    self.set_view(next);
                }
                PaletteCommand::ToggleDetails => self.details_open = !self.details_open,
                PaletteCommand::EditPath => self.begin_path_edit(cx),
                PaletteCommand::Rename => self.begin_rename(cx),
                PaletteCommand::NewFolder => self.new_folder(cx),
                PaletteCommand::NewFile => self.new_file(cx),
                PaletteCommand::Delete => self.delete_selected(cx),
                PaletteCommand::Restore => self.restore_selection(cx),
                PaletteCommand::EmptyRecycle => self.request_empty_recycle(cx),
                PaletteCommand::Copy => self.copy_selection(false, cx),
                PaletteCommand::Cut => self.copy_selection(true, cx),
                PaletteCommand::Paste => self.paste(cx),
                PaletteCommand::QuickLook => self.open_quick_look(cx),
                PaletteCommand::Terminal => self.open_terminal(cx),
                PaletteCommand::DiskUsage => self.open_disk_analyzer(cx),
                PaletteCommand::Uninstaller => self.open_uninstaller(cx),
                PaletteCommand::CopyPath => {
                    let path = self.current_path();
                    self.copy_path(path, cx);
                }
                PaletteCommand::ToggleSplit => self.toggle_split(cx),
                PaletteCommand::ComparePanes => self.open_pane_compare(cx),
                PaletteCommand::TogglePreview => self.toggle_preview(cx),
                PaletteCommand::Sessions => {
                    self.sessions_open = true;
                    self.session_name.clear();
                }
                PaletteCommand::NewWindow => {
                    let path = self.current_path();
                    self.open_new_window_at(path, cx);
                }
                PaletteCommand::PinTab => {
                    let active = self.pane().active;
                    self.toggle_pin_tab(active, cx);
                }
                PaletteCommand::RenameTab => {
                    let active = self.pane().active;
                    self.begin_tab_rename(active, cx);
                }
                PaletteCommand::ConnectRemote => self.open_remote_connect(cx),
                PaletteCommand::QuickSearch => self.open_quick_search(cx),
                PaletteCommand::Convert => self.open_convert(cx),
                PaletteCommand::Organize => self.open_organizer(cx),
                PaletteCommand::AddToShelf => self.shelf_add_selection(cx),
                PaletteCommand::ToggleShelf => self.toggle_shelf(cx),
                PaletteCommand::ClearShelf => self.shelf_clear(cx),
            }
        }
        self.palette_open = false;
        self.palette_query.clear();
        self.palette_active = 0;
        cx.notify();
    }
}
