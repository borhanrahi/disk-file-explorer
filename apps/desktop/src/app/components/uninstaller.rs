//! The Deep Uninstaller page: inventory, leftover scanning and cleanup.

use dfe_core::{InstallScope, InstalledApp, LeftoverKind};
use dfe_vfs::{delete_registry_key, scan_leftovers};
use gpui::{
    ClickEvent, Context, Div, FontWeight, ParentElement, Stateful, StatefulInteractiveElement,
    Styled, div, prelude::*, px, rgb, rgba,
};

use crate::app::{AppChip, ExplorerApp};
use crate::icons;
use crate::state::format_bytes;
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn inspect_app(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(app) = self.apps.iter().find(|app| app.id == id).cloned() else {
            return;
        };
        self.app_active = Some(id);
        self.leftover = None;
        self.leftover_scanning = true;
        self.confirm_registry = false;
        self.leftover_task = Some(cx.spawn(async move |this, cx| {
            let report = cx.background_spawn(async move { scan_leftovers(&app) }).await;
            this.update(cx, |this, cx| {
                this.leftover = Some(report);
                this.leftover_scanning = false;
                this.leftover_task = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(crate) fn clean_leftovers(&mut self, cx: &mut Context<Self>) {
        let Some(report) = self.leftover.clone() else {
            return;
        };
        let mut removed = 0;
        let mut failed = 0;
        for item in report
            .items
            .iter()
            .filter(|item| item.kind == LeftoverKind::File)
        {
            match trash::delete(&item.path) {
                Ok(()) => removed += 1,
                Err(_) => failed += 1,
            }
        }
        self.notice = Some(if failed == 0 {
            format!("Moved {removed} leftover item(s) to the Recycle Bin")
        } else {
            format!("Moved {removed}, {failed} failed")
        });
        if let Some(id) = self.app_active.clone() {
            self.inspect_app(id, cx);
        }
        cx.notify();
    }

    pub(crate) fn app_row(
        &mut self,
        app: &InstalledApp,
        index: usize,
        selected: bool,
        active: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (tone, ink) = app_tone(index);
        let meta = app_meta(app);
        let name = app.name.clone();
        let row_id = app.id.clone();
        let check_id = app.id.clone();
        let inspect_id = app.id.clone();
        let uninstall_id = app.id.clone();
        let can_uninstall =
            app.uninstall_string.is_some() || app.quiet_uninstall_string.is_some();

        div()
            .id(("app-row", index))
            .rounded(px(theme::RADIUS_XL))
            .border_1()
            .border_color(if selected || active {
                rgba(theme::accent_alpha(0x40))
            } else {
                rgba(theme::BORDER_SOFT)
            })
            .bg(if selected {
                rgba(theme::ACCENT_WASH)
            } else {
                rgb(theme::WINDOW)
            })
            .p_4()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::RAISED_HOVER)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.inspect_app(row_id.clone(), cx);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .min_w_0()
                    .child(
                        div()
                            .id(("app-check", index))
                            .size(px(18.))
                            .rounded(px(theme::RADIUS_XS))
                            .border_1()
                            .border_color(if selected {
                                rgb(theme::ACCENT)
                            } else {
                                rgba(theme::BORDER_STRONG)
                            })
                            .bg(if selected {
                                rgb(theme::ACCENT)
                            } else {
                                rgba(0x00000000)
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                if let Some(position) =
                                    this.app_selection.iter().position(|id| id == &check_id)
                                {
                                    this.app_selection.remove(position);
                                } else {
                                    this.app_selection.push(check_id.clone());
                                }
                                cx.notify();
                            }))
                            .when(selected, |check| {
                                check.child(icons::icon(icons::CHECK, 12., theme::ON_ACCENT))
                            }),
                    )
                    .child(
                        div()
                            .size(px(44.))
                            .flex_none()
                            .rounded(px(theme::RADIUS_LG))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(tone))
                            .child(icons::icon(icons::PACKAGE, 22., ink)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(theme::FONT_TITLE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT))
                                    .child(name),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(theme::FONT_META))
                                    .text_color(rgb(theme::MUTED))
                                    .child(meta),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_none()
                    .child(
                        ui::pill_button(("app-inspect", index), "Inspect", icons::SEARCH).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.inspect_app(inspect_id.clone(), cx);
                            }),
                        ),
                    )
                    .child(
                        div()
                            .id(("app-uninstall", index))
                            .h(px(28.))
                            .px_3()
                            .rounded_full()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_size(px(theme::FONT_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .when(can_uninstall, |button| {
                                button
                                    .cursor_pointer()
                                    .text_color(rgb(theme::ACCENT))
                                    .bg(rgba(theme::ACCENT_WASH))
                                    .hover(|style| style.bg(rgba(theme::accent_alpha(0x24))))
                                    .active(|style| style.opacity(0.8))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.uninstall_ids(vec![uninstall_id.clone()], cx);
                                    }))
                            })
                            .when(!can_uninstall, |button| {
                                button
                                    .text_color(rgb(theme::FAINT))
                                    .bg(rgba(theme::BORDER_SOFT))
                            })
                            .child(icons::icon(
                                icons::TRASH_2,
                                13.,
                                if can_uninstall {
                                    theme::ACCENT
                                } else {
                                    theme::FAINT
                                },
                            ))
                            .child("Uninstall"),
                    ),
            )
    }

    pub(crate) fn app_chip_row(&mut self, cx: &mut Context<Self>) -> Div {
        let chips = [
            (AppChip::All, format!("All Apps ({})", self.apps.len())),
            (AppChip::Large, "Large > 1 GB".to_string()),
            (AppChip::User, "Per-user".to_string()),
            (AppChip::Machine, "Machine-wide".to_string()),
        ];
        let mut row = div().flex_none().flex().items_center().gap_2();
        for (index, (chip, label)) in chips.into_iter().enumerate() {
            let active = self.apps_chip == chip;
            row = row.child(
                div()
                    .id(("app-chip", index))
                    .h(px(28.))
                    .px_3()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(theme::FONT_UI))
                    .font_weight(FontWeight::MEDIUM)
                    .when(active, |pill| {
                        pill.bg(rgb(theme::ACCENT))
                            .text_color(rgb(theme::ON_ACCENT))
                    })
                    .when(!active, |pill| {
                        pill.border_1()
                            .border_color(rgba(theme::BORDER))
                            .text_color(rgb(theme::MUTED))
                            .hover(|style| style.bg(rgba(theme::HOVER)))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.apps_chip = chip;
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        row
    }

    pub(crate) fn app_search(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let editing = self.apps_filter_editing;
        let empty = self.apps_filter.is_empty();
        let text = if empty {
            "Filter apps…".to_string()
        } else {
            self.apps_filter.clone()
        };
        div()
            .id("apps-search")
            .w(px(230.))
            .h(px(theme::ADDRESS_FIELD_H))
            .rounded_full()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .border_1()
            .border_color(if editing {
                rgba(theme::accent_alpha(0x66))
            } else {
                rgba(theme::BORDER)
            })
            .bg(if editing {
                rgba(theme::ACCENT_WASH)
            } else {
                rgb(theme::RAISED)
            })
            .cursor_pointer()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.apps_filter_editing = true;
                cx.notify();
            }))
            .child(icons::icon(
                icons::SEARCH,
                15.,
                if editing {
                    theme::ACCENT
                } else {
                    theme::MUTED
                },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(theme::FONT_BODY))
                    .text_color(if empty {
                        rgb(theme::FAINT)
                    } else {
                        rgb(theme::TEXT)
                    })
                    .child(text),
            )
            .when(editing, |input| {
                input.child(div().w(px(1.)).h(px(14.)).bg(rgb(theme::ACCENT)))
            })
            .when(!empty, |input| {
                input.child(
                    div()
                        .id("apps-search-clear")
                        .size(px(18.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgba(theme::HOVER_STRONG)))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.apps_filter.clear();
                            cx.notify();
                        }))
                        .child(icons::icon(icons::X, 12., theme::MUTED)),
                )
            })
    }

    pub(crate) fn batch_button(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let count = self.app_selection.len();
        div()
            .id("apps-batch")
            .h(px(theme::ADDRESS_FIELD_H))
            .px_4()
            .rounded_full()
            .flex()
            .items_center()
            .gap_2()
            .text_size(px(theme::FONT_UI))
            .font_weight(FontWeight::SEMIBOLD)
            .when(count > 0, |button| {
                button
                    .bg(rgb(theme::ACCENT))
                    .text_color(rgb(theme::ON_ACCENT))
                    .cursor_pointer()
                    .hover(|style| style.opacity(0.9))
                    .active(|style| style.opacity(0.8))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let ids = this.app_selection.clone();
                        this.uninstall_ids(ids, cx);
                    }))
            })
            .when(count == 0, |button| {
                button
                    .bg(rgba(theme::BORDER_SOFT))
                    .text_color(rgb(theme::FAINT))
            })
            .child(format!("Batch Remove ({count})"))
    }

    pub(crate) fn clean_registry(&mut self, cx: &mut Context<Self>) {
        let Some(report) = self.leftover.clone() else {
            return;
        };
        if !self.confirm_registry {
            self.confirm_registry = true;
            cx.notify();
            return;
        }
        let keys: Vec<String> = report
            .items
            .iter()
            .filter(|item| item.kind == LeftoverKind::Registry)
            .map(|item| item.path.clone())
            .collect();
        let mut removed = 0;
        let mut failed = 0;
        for key in &keys {
            match delete_registry_key(key) {
                Ok(()) => removed += 1,
                Err(_) => failed += 1,
            }
        }
        self.confirm_registry = false;
        self.notice = Some(if failed == 0 {
            format!("Removed {removed} registry key(s)")
        } else {
            format!("Removed {removed} registry key(s), {failed} failed (try running as administrator)")
        });
        if let Some(id) = self.app_active.clone() {
            self.inspect_app(id, cx);
        }
        cx.notify();
    }

    pub(crate) fn active_app_details(&mut self, cx: &mut Context<Self>) -> Div {
        let Some(app) = self
            .app_active
            .as_ref()
            .and_then(|id| self.apps.iter().find(|app| &app.id == id))
            .cloned()
        else {
            return div();
        };
        let command = app
            .uninstall_command(false)
            .unwrap_or_else(|| "No uninstaller registered".to_string());
        let active_id = self.app_active.clone();
        let confirm_registry = self.confirm_registry;
        let report = self
            .leftover
            .clone()
            .filter(|report| active_id.as_deref() == Some(report.app_id.as_str()));
        div()
            .flex_none()
            .rounded(px(theme::RADIUS_LG))
            .border_1()
            .border_color(rgba(theme::BORDER))
            .bg(rgb(theme::WINDOW))
            .p_4()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(px(theme::FONT_TINY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::ACCENT))
                    .child(format!("INSPECTING · {}", app.name.to_uppercase())),
            )
            .child(
                div()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::MUTED))
                    .child(format!(
                        "{} · {} · {}",
                        app.publisher
                            .clone()
                            .unwrap_or_else(|| "Unknown publisher".into()),
                        app.version.clone().unwrap_or_else(|| "no version".into()),
                        match app.scope {
                            InstallScope::Machine => "machine",
                            InstallScope::User => "current user",
                        }
                    )),
            )
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::FAINT))
                    .truncate()
                    .child(format!(
                        "install: {}",
                        app.install_location
                            .clone()
                            .unwrap_or_else(|| "not declared".into())
                    )),
            )
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::FAINT))
                    .truncate()
                    .child(format!("uninstall: {command}")),
            )
            .when(self.leftover_scanning, |card| {
                card.child(
                    div()
                        .pt_1()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::FAINT))
                        .child(icons::icon(icons::SEARCH, 12., theme::FAINT))
                        .child("Scanning leftovers…"),
                )
            })
            .when_some(report, |card, report| {
                let registry = report
                    .items
                    .iter()
                    .filter(|item| item.kind == LeftoverKind::Registry)
                    .count();
                card.child(
                    div()
                        .pt_2()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(theme::FONT_TINY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme::ACCENT))
                                        .child(format!(
                                            "LEFTOVERS · {} ITEMS",
                                            report.items.len()
                                        )),
                                )
                                .child(
                                    div()
                                        .font_features(ui::tnum())
                                        .text_size(px(theme::FONT_TINY))
                                        .text_color(rgb(theme::MUTED))
                                        .child(format_bytes(report.total_size)),
                                ),
                        )
                        .child(
                            div()
                                .id("leftover-list")
                                .max_h(px(126.))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .children(report.items.iter().take(24).map(|item| {
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .py_0p5()
                                        .child(icons::icon(
                                            if item.kind == LeftoverKind::Registry {
                                                icons::DATABASE
                                            } else {
                                                icons::FOLDER
                                            },
                                            12.,
                                            theme::FAINT,
                                        ))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::FONT_TINY))
                                                .text_color(rgb(theme::MUTED))
                                                .child(item.path.clone()),
                                        )
                                        .when(item.kind == LeftoverKind::File, |row| {
                                            row.child(
                                                div()
                                                    .font_features(ui::tnum())
                                                    .text_size(px(theme::FONT_TINY))
                                                    .text_color(rgb(theme::FAINT))
                                                    .child(format_bytes(item.size)),
                                            )
                                        })
                                        .child(confidence_badge(item.confidence))
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().flex_1())
                                .when(registry > 0, |row| {
                                    row.child(
                                        div()
                                            .id("clean-registry")
                                            .h(px(28.))
                                            .px_3()
                                            .rounded_full()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .cursor_pointer()
                                            .text_size(px(theme::FONT_UI))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(if confirm_registry {
                                                theme::ROSE
                                            } else {
                                                theme::ACCENT
                                            }))
                                            .bg(rgba(if confirm_registry {
                                                theme::accent_alpha(0x24)
                                            } else {
                                                theme::ACCENT_WASH
                                            }))
                                            .hover(|style| {
                                                style.bg(rgba(theme::accent_alpha(0x24)))
                                            })
                                            .active(|style| style.opacity(0.8))
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _, cx| {
                                                    this.clean_registry(cx);
                                                },
                                            ))
                                            .child(icons::icon(
                                                icons::DATABASE,
                                                13.,
                                                if confirm_registry {
                                                    theme::ROSE
                                                } else {
                                                    theme::ACCENT
                                                },
                                            ))
                                            .child(if confirm_registry {
                                                format!("Confirm {registry} key(s)")
                                            } else {
                                                "Remove registry keys".to_string()
                                            }),
                                    )
                                })
                                .child(
                                    ui::pill_button(
                                        "clean-leftovers",
                                        "Clean files",
                                        icons::TRASH_2,
                                    )
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.clean_leftovers(cx);
                                    })),
                                ),
                        ),
                )
            })
    }

    pub(crate) fn uninstaller_view(&mut self, cx: &mut Context<Self>) -> Div {
        let apps = self.filtered_apps();
        let shown = apps.len();
        let mut list = div()
            .id("apps-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2()
            .pb_3();
        if apps.is_empty() {
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .py_8()
                    .text_size(px(theme::FONT_BODY))
                    .text_color(rgb(theme::FAINT))
                    .child(icons::icon(icons::PACKAGE, 24., theme::FAINT))
                    .child("No apps match this filter"),
            );
        }
        for (index, app) in apps.into_iter().enumerate() {
            let selected = self.app_selection.iter().any(|id| id == &app.id);
            let active = self.app_active.as_deref() == Some(app.id.as_str());
            list = list.child(self.app_row(&app, index, selected, active, cx));
        }

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_4()
            .px_6()
            .pt_5()
            .pb_4()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_family(theme::DISPLAY_FONT)
                                    .text_size(px(theme::FONT_DISPLAY))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT))
                                    .truncate()
                                    .child("Deep Uninstaller"),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::FONT_BODY))
                                    .text_color(rgb(theme::MUTED))
                                    .child(format!(
                                        "{} installed apps · {shown} shown · Leftover scanner with confidence scoring",
                                        self.apps.len()
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_none()
                            .child(self.app_search(cx))
                            .child(self.batch_button(cx))
                            .child(
                                ui::icon_button("apps-refresh", icons::ROTATE_CW, false).on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.refresh_apps(cx);
                                    }),
                                ),
                            ),
                    ),
            )
            .child(self.app_chip_row(cx))
            .child(list)
            .when(self.app_active.is_some(), |view| {
                view.child(self.active_app_details(cx))
            })
    }

}

fn app_meta(app: &InstalledApp) -> String {
    let mut parts = Vec::new();
    if let Some(size) = app.estimated_size {
        parts.push(format_bytes(size));
    }
    if let Some(version) = &app.version {
        parts.push(format!("v{version}"));
    }
    if let Some(publisher) = &app.publisher {
        parts.push(publisher.clone());
    }
    parts.push(match app.scope {
        InstallScope::Machine => "Machine".to_string(),
        InstallScope::User => "User".to_string(),
    });
    parts.join(" · ")
}

fn app_tone(index: usize) -> (u32, u32) {
    const TONES: [(u32, u32); 4] = [
        (theme::FOLDER_PERIWINKLE, theme::ON_FOLDER_PERIWINKLE),
        (theme::FOLDER_AMBER, theme::ON_FOLDER_AMBER),
        (theme::FOLDER_ROSE, theme::ON_FOLDER_ROSE),
        (theme::FOLDER_MINT, theme::ON_FOLDER_MINT),
    ];
    TONES[index % TONES.len()]
}

fn confidence_badge(confidence: u8) -> Div {
    let (background, foreground) = if confidence >= 90 {
        (theme::FOLDER_MINT, theme::ON_FOLDER_MINT)
    } else if confidence >= 70 {
        (theme::FOLDER_AMBER, theme::ON_FOLDER_AMBER)
    } else {
        (theme::FOLDER_ROSE, theme::ON_FOLDER_ROSE)
    };
    div()
        .flex_none()
        .rounded_full()
        .px_1p5()
        .py_0p5()
        .bg(rgb(background))
        .text_size(px(theme::FONT_TINY))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(foreground))
        .child(format!("{confidence}%"))
}

