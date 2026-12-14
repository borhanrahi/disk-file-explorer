//! Sidebar navigation, quick access and drive capacity.

use dfe_core::DriveKind;
use gpui::{
    ClickEvent, Context, Div, ElementId, FontWeight, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, div, prelude::*, px, relative, rgb, rgba,
};

use crate::app::{AppPage, ExplorerApp, NavAction, same_path};
use crate::icons;
use crate::state::format_bytes;
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn sidebar_nav(&mut self, cx: &mut Context<Self>) -> Div {
        let uninstaller_active = self.page == AppPage::Uninstaller;
        let disk_active = self.page == AppPage::DiskAnalyzer;
        let storage_active = self.page == AppPage::Storage;
        let explorer_active = self.page == AppPage::Explorer;
        let app_count = self.apps.len();
        div()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(self.nav_pill(
                0,
                "Explorer",
                icons::FOLDER,
                explorer_active,
                None,
                NavAction::Explorer,
                cx,
            ))
            .child(self.nav_pill(
                1,
                "Disk Analyzer",
                icons::HARD_DRIVE,
                disk_active,
                Some("$MFT".to_string()),
                NavAction::Disk,
                cx,
            ))
            .child(self.nav_pill(
                2,
                "Storage",
                icons::DATABASE,
                storage_active,
                None,
                NavAction::Storage,
                cx,
            ))
            .child(self.nav_pill(
                3,
                "Media Engine",
                icons::VIDEO,
                false,
                None,
                NavAction::Media,
                cx,
            ))
            .child(self.nav_pill(
                4,
                "Uninstaller",
                icons::PACKAGE,
                uninstaller_active,
                Some(app_count.to_string()).filter(|count| count != "0"),
                NavAction::Uninstaller,
                cx,
            ))
    }

    fn nav_pill(
        &mut self,
        index: usize,
        label: &'static str,
        icon: &'static [u8],
        active: bool,
        badge: Option<String>,
        action: NavAction,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(("nav-pill", index))
            .h(px(34.))
            .w_full()
            .px_3()
            .rounded_full()
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_size(px(theme::FONT_UI))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if active {
                rgb(theme::ACCENT_SOFT)
            } else {
                rgb(theme::MUTED)
            })
            .when(active, |pill| pill.bg(rgba(theme::ACCENT_WASH)))
            .when(!active, |pill| {
                pill.hover(|style| style.bg(rgba(theme::HOVER)))
            })
            .active(|style| style.opacity(0.85))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| match action {
                NavAction::Explorer => this.set_page(AppPage::Explorer, cx),
                NavAction::Disk => this.open_disk_analyzer(cx),
                NavAction::Storage => this.open_storage(cx),
                NavAction::Media => this.open_quick_look(cx),
                NavAction::Uninstaller => this.set_page(AppPage::Uninstaller, cx),
            }))
            .child(icons::icon(
                icon,
                16.,
                if active { theme::ACCENT } else { theme::SLATE },
            ))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .when_some(badge, |pill, badge| {
                pill.child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::FAINT))
                        .child(badge),
                )
            })
    }

    pub(crate) fn sidebar(&mut self, cx: &mut Context<Self>) -> Div {
        let current = self.current_path();
        let column = div()
            .w(px(theme::SIDEBAR_W))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .rounded(px(theme::RADIUS_XL))
            .bg(rgb(theme::PANEL))
            .py_1();

        let mut scroll = div()
            .id("sidebar-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_2()
            .pb_2();

        if self.page == AppPage::Explorer {
            scroll = scroll.child(
                div().pt_2().child(
                    div()
                        .id("sidebar-new-folder")
                        .h(px(34.))
                        .w_full()
                        .rounded_full()
                        .bg(rgb(theme::ACCENT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .cursor_pointer()
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::ON_ACCENT))
                        .hover(|style| style.opacity(0.9))
                        .active(|style| style.opacity(0.8))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.new_folder(cx)))
                        .child(icons::icon(icons::PLUS, 14., theme::ON_ACCENT))
                        .child("New folder"),
                ),
            );
        }
        scroll = scroll.child(div().pt_3().child(self.sidebar_nav(cx)));
        if self.page == AppPage::DiskAnalyzer && !self.junk_locations.is_empty() {
            scroll = scroll.child(ui::section_label("JUNK PRESETS"));
            for (index, junk) in self.junk_locations.clone().into_iter().enumerate() {
                let path = junk.path.clone();
                let size = self
                    .junk_stats
                    .iter()
                    .find(|(_, stat_path, _)| stat_path == &path)
                    .map(|(_, _, size)| *size);
                let armed = self.junk_armed.as_deref() == Some(path.as_str());
                let clean_path = path.clone();
                scroll = scroll.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            sidebar_item(("junk", index), &junk.label, icons::TRASH_2, false)
                                .flex_1()
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.navigate(path.clone(), cx);
                                    this.start_scan(cx);
                                })),
                        )
                        .when_some(size, |row, size| {
                            row.child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::FONT_TINY))
                                    .text_color(rgb(theme::FAINT))
                                    .child(format_bytes(size)),
                            )
                        })
                        .child(
                            div()
                                .id(("junk-clean", index))
                                .size(px(24.))
                                .rounded(px(theme::RADIUS_XS))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .when(armed, |button| button.bg(rgb(theme::ROSE)))
                                .when(!armed, |button| {
                                    button.hover(|style| style.bg(rgba(theme::HOVER_STRONG)))
                                })
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    if this.junk_armed.as_deref() == Some(clean_path.as_str()) {
                                        this.junk_armed = None;
                                        this.junk_selected.clear();
                                        this.junk_selected.insert(clean_path.clone());
                                        this.clean_selected_junk(cx);
                                    } else {
                                        this.junk_armed = Some(clean_path.clone());
                                        this.notice = Some(format!(
                                            "Click the bin again to clean {clean_path}"
                                        ));
                                        cx.notify();
                                    }
                                }))
                                .child(icons::icon(
                                    if armed { icons::CHECK } else { icons::TRASH_2 },
                                    12.,
                                    if armed { theme::ON_ACCENT } else { theme::MUTED },
                                )),
                        ),
                );
            }
        }
        scroll = scroll.child(ui::section_label("QUICK ACCESS"));
        for (index, location) in self.locations.clone().into_iter().enumerate() {
            let path = location.path.clone();
            let active = same_path(&current, &path);
            let icon = ui::location_icon(&location.id);
            scroll = scroll.child(
                sidebar_item(("loc", index), &location.label, icon, active).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.navigate(path.clone(), cx);
                        this.set_page(AppPage::Explorer, cx);
                    },
                )),
            );
        }

        let mut drives_panel = div()
            .flex_none()
            .px_2()
            .pb_2()
            .flex()
            .flex_col()
            .child(ui::section_label("DRIVES"));
        for (index, drive) in self.drives.clone().into_iter().enumerate() {
            let mount = drive.mount_point.clone();
            let active = same_path(&current, &mount);
            let used = drive.total_bytes.saturating_sub(drive.free_bytes);
            let percent = if drive.total_bytes > 0 {
                used as f32 / drive.total_bytes as f32
            } else {
                0.
            };
            let bar_color = if percent > 0.9 {
                theme::ROSE
            } else if percent > 0.7 {
                theme::AMBER
            } else {
                theme::ACCENT
            };
            let label = drive.label.clone().unwrap_or_else(|| drive.name.clone());
            let free = format_bytes(drive.free_bytes);
            let total = format_bytes(drive.total_bytes);
            let drive_icon = match drive.kind {
                DriveKind::Optical => icons::DISC_3,
                DriveKind::Network => icons::EXTERNAL_LINK,
                _ => icons::HARD_DRIVE,
            };

            drives_panel = drives_panel.child(
                div()
                    .id(("drive", index))
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded(px(theme::RADIUS_LG))
                    .border_1()
                    .border_color(if active {
                        rgba(theme::accent_alpha(0x33))
                    } else {
                        rgba(0x00000000)
                    })
                    .flex()
                    .gap_2()
                    .cursor_pointer()
                    .when(active, |item| item.bg(rgba(theme::ACCENT_WASH)))
                    .when(!active, |item| {
                        item.hover(|style| style.bg(rgba(theme::HOVER)))
                    })
                    .active(|style| style.opacity(0.9))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.navigate(mount.clone(), cx);
                        if this.page == AppPage::DiskAnalyzer {
                            this.start_scan(cx);
                        }
                    }))
                    .child(icons::icon(
                        drive_icon,
                        16.,
                        if active {
                            theme::ACCENT_SOFT
                        } else {
                            theme::SLATE
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(theme::FONT_UI))
                                            .text_color(rgb(theme::TEXT_SOFT))
                                            .child(label),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .px_1()
                                            .rounded(px(theme::RADIUS_XS))
                                            .bg(rgba(theme::BORDER_SOFT))
                                            .text_size(px(theme::FONT_TINY))
                                            .text_color(rgb(theme::FAINT))
                                            .child(drive.name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .h(px(4.))
                                    .w_full()
                                    .rounded_full()
                                    .bg(rgba(theme::TRACK))
                                    .child(
                                        div()
                                            .h_full()
                                            .rounded_full()
                                            .bg(rgb(bar_color))
                                            .w(relative(percent)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::FONT_TINY))
                                    .text_color(rgb(theme::FAINT))
                                    .child(format!("{free} free of {total}")),
                            ),
                    ),
            );
        }

        column.child(scroll.child(drives_panel))
    }
}

fn sidebar_item(
    id: impl Into<ElementId>,
    label: &str,
    icon: &'static [u8],
    active: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(34.))
        .w_full()
        .px_3()
        .rounded_full()
        .border_1()
        .border_color(if active {
            rgba(theme::accent_alpha(0x33))
        } else {
            rgba(0x00000000)
        })
        .flex()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(theme::FONT_UI))
        .text_color(if active {
            rgb(theme::TEXT)
        } else {
            rgb(theme::MUTED)
        })
        .when(active, |item| item.bg(rgba(theme::ACCENT_WASH)))
        .when(!active, |item| {
            item.hover(|style| {
                style
                    .bg(rgba(theme::HOVER))
                    .text_color(rgb(theme::TEXT_SOFT))
            })
        })
        .child(icons::icon(
            icon,
            16.,
            if active {
                theme::ACCENT_SOFT
            } else {
                theme::SLATE
            },
        ))
        .child(label.to_string())
}