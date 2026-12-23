//! Sidebar navigation, quick access and drive capacity.

use dfe_core::DriveKind;
use gpui::{
    ClickEvent, Context, Div, ElementId, FontWeight, MouseButton, MouseDownEvent, ParentElement,
    Stateful, StatefulInteractiveElement, Styled, div, prelude::*, px, relative, rgb, rgba,
};

use crate::app::{AppPage, ContextMenuState, ExplorerApp, NavAction, same_path};
use crate::icons;
use crate::state::format_bytes;
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn sidebar_nav(&mut self, cx: &mut Context<Self>) -> Div {
        let uninstaller_active = self.page == AppPage::Uninstaller;
        let disk_active = self.page == AppPage::DiskAnalyzer;
        let storage_active = self.page == AppPage::Storage;
        let junk_active = self.page == AppPage::JunkCleaner;
        let explorer_active = self.page == AppPage::Explorer;
        let dashboard_active = self.page == AppPage::Dashboard;
        let settings_active = self.page == AppPage::Settings;
        let media_active = self.page == AppPage::Media;
        let app_count = self.apps.len();
        div()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(self.nav_pill(
                6,
                crate::i18n::t("page-dashboard"),
                icons::APP_WINDOW,
                dashboard_active,
                None,
                NavAction::Dashboard,
                cx,
            ))
            .child(self.nav_pill(
                0,
                crate::i18n::t("page-explorer"),
                icons::FOLDER,
                explorer_active,
                None,
                NavAction::Explorer,
                cx,
            ))
            .child(self.nav_pill(
                1,
                crate::i18n::t("page-disk-analyzer"),
                icons::HARD_DRIVE,
                disk_active,
                Some("$MFT".to_string()),
                NavAction::Disk,
                cx,
            ))
            .child(self.nav_pill(
                2,
                crate::i18n::t("page-storage"),
                icons::DATABASE,
                storage_active,
                None,
                NavAction::Storage,
                cx,
            ))
            .child(self.nav_pill(
                3,
                crate::i18n::t("page-junk-cleaner"),
                icons::TRASH_2,
                junk_active,
                None,
                NavAction::JunkCleaner,
                cx,
            ))
            .child(self.nav_pill(
                4,
                crate::i18n::t("page-media"),
                icons::VIDEO,
                media_active,
                None,
                NavAction::Media,
                cx,
            ))
            .child(self.nav_pill(
                5,
                crate::i18n::t("page-uninstaller"),
                icons::PACKAGE,
                uninstaller_active,
                Some(app_count.to_string()).filter(|count| count != "0"),
                NavAction::Uninstaller,
                cx,
            ))
            .child(self.nav_pill(
                7,
                crate::i18n::t("page-settings"),
                icons::APP_WINDOW,
                settings_active,
                None,
                NavAction::Settings,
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
        let narrow = self.window_width < 980.;
        div()
            .id(("nav-pill", index))
            .h(px(34.))
            .w_full()
            .when(narrow, |pill| pill.px_2().gap_1p5())
            .when(!narrow, |pill| pill.px_3().gap_2())
            .rounded_full()
            .flex()
            .items_center()
            .cursor_pointer()
            .text_size(px(theme::FONT_UI))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if active {
                rgb(theme::accent_soft())
            } else {
                rgb(theme::muted())
            })
            .when(active, |pill| pill.bg(rgba(theme::accent_wash())))
            .when(!active, |pill| {
                pill.hover(|style| style.bg(rgba(theme::hover())))
            })
            .active(|style| style.opacity(0.85))
            .on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| match action {
                    NavAction::Explorer => this.set_page(AppPage::Explorer, cx),
                    NavAction::Dashboard => this.open_dashboard(cx),
                    NavAction::Disk => this.open_disk_analyzer_from_sidebar(cx),
                    NavAction::Storage => this.open_storage(cx),
                    NavAction::JunkCleaner => this.open_junk_cleaner(cx),
                    NavAction::Media => this.open_media_page(cx),
                    NavAction::Uninstaller => this.open_uninstaller(cx),
                    NavAction::Settings => this.open_settings(cx),
                }),
            )
            .child(icons::icon(
                icon,
                16.,
                if active {
                    theme::accent()
                } else {
                    theme::slate()
                },
            ))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .when_some(badge.filter(|_| !narrow), |pill, badge| {
                pill.child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::faint()))
                        .child(badge),
                )
            })
    }

    pub(crate) fn sidebar(&mut self, cx: &mut Context<Self>) -> Div {
        let current = self.current_path();
        let width = self.sidebar_width();
        let column = div()
            .w(px(width))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .rounded(px(theme::RADIUS_XL))
            .bg(rgb(theme::panel()))
            .py_1();

        let mut scroll = div()
            .id("sidebar-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scrollbar_width(px(8.))
            .px_2()
            .pb_2();

        if self.page == AppPage::Explorer && !self.recycle_view() {
            scroll = scroll.child(
                div().pt_2().child(
                    div()
                        .id("sidebar-new-folder")
                        .h(px(34.))
                        .w_full()
                        .rounded_full()
                        .bg(rgb(theme::accent()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .cursor_pointer()
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(theme::FONT_UI))
                        .text_color(rgb(theme::on_accent()))
                        .hover(|style| style.opacity(0.9))
                        .active(|style| style.opacity(0.8))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.new_folder(cx)))
                        .child(icons::icon(icons::PLUS, 14., theme::on_accent()))
                        .child(crate::i18n::t("action-new-folder")),
                ),
            );
        }
        scroll = scroll.child(div().pt_3().child(self.sidebar_nav(cx)));
        scroll = scroll.child(ui::section_label(crate::i18n::t("nav-quick-access")));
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
            .child(ui::section_label(crate::i18n::t("nav-drives")));
        for (index, drive) in self.drives.clone().into_iter().enumerate() {
            let mount = drive.mount_point.clone();
            let menu_mount = mount.clone();
            let active = same_path(&current, &mount);
            let used = drive.total_bytes.saturating_sub(drive.free_bytes);
            let percent = if drive.total_bytes > 0 {
                used as f32 / drive.total_bytes as f32
            } else {
                0.
            };
            let bar_color = if percent > 0.9 {
                theme::rose()
            } else if percent > 0.7 {
                theme::amber()
            } else {
                theme::accent()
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
                    .when(active, |item| item.bg(rgba(theme::accent_wash())))
                    .when(!active, |item| {
                        item.hover(|style| style.bg(rgba(theme::hover())))
                    })
                    .active(|style| style.opacity(0.9))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if this.page == AppPage::DiskAnalyzer {
                            this.navigate_keep_page(mount.clone(), cx);
                        } else {
                            this.navigate(mount.clone(), cx);
                            this.set_page(AppPage::Explorer, cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            if this.page == AppPage::DiskAnalyzer {
                                this.navigate_keep_page(menu_mount.clone(), cx);
                            } else {
                                this.navigate(menu_mount.clone(), cx);
                                this.set_page(AppPage::Explorer, cx);
                            }
                            this.context_menu = Some(ContextMenuState::new(
                                f32::from(event.position.x),
                                f32::from(event.position.y),
                                false,
                                None,
                            ));
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .child(icons::icon(
                        drive_icon,
                        16.,
                        if active {
                            theme::accent_soft()
                        } else {
                            theme::slate()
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
                                            .text_color(rgb(theme::text_soft()))
                                            .child(label),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .px_1()
                                            .rounded(px(theme::RADIUS_XS))
                                            .bg(rgba(theme::border_soft()))
                                            .text_size(px(theme::FONT_TINY))
                                            .text_color(rgb(theme::faint()))
                                            .child(drive.name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .h(px(4.))
                                    .w_full()
                                    .rounded_full()
                                    .bg(rgba(theme::track()))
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
                                    .text_color(rgb(theme::faint()))
                                    .child(format!("{free} free of {total}")),
                            ),
                    ),
            );
        }

        scroll = scroll.child(drives_panel);

        let mut remote_panel = div()
            .flex_none()
            .px_2()
            .pb_2()
            .flex()
            .flex_col()
            .child(ui::section_label(crate::i18n::t("nav-remote")));
        for (index, remote) in self.settings.remotes.clone().into_iter().enumerate() {
            let target = remote.url.clone();
            let active = current.starts_with(&remote.url);
            remote_panel = remote_panel.child(
                sidebar_item(
                    ("remote", index),
                    &remote.label,
                    icons::EXTERNAL_LINK,
                    active,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.navigate(target.clone(), cx);
                    this.set_page(AppPage::Explorer, cx);
                })),
            );
        }
        remote_panel = remote_panel.child(
            div()
                .id("remote-connect")
                .h(px(32.))
                .w_full()
                .px_3()
                .rounded_full()
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::muted()))
                .hover(|style| style.bg(rgba(theme::hover())))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.open_remote_connect(cx);
                }))
                .child(icons::icon(icons::PLUS, 14., theme::slate()))
                .child("Connect to server…"),
        );
        scroll = scroll.child(remote_panel);

        if !self.network_hosts.is_empty() {
            let mut network_panel = div()
                .flex_none()
                .px_2()
                .pb_2()
                .flex()
                .flex_col()
                .child(ui::section_label(crate::i18n::t("nav-network")));
            for (index, host) in self.network_hosts.clone().into_iter().enumerate() {
                let target = format!(r"\\{}", host.name);
                let active = same_path(&current, &target);
                let label = host.name.clone();
                network_panel = network_panel.child(
                    sidebar_item(
                        ("network-host", index),
                        &label,
                        icons::EXTERNAL_LINK,
                        active,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.navigate(target.clone(), cx);
                            this.set_page(AppPage::Explorer, cx);
                        },
                    )),
                );
            }
            scroll = scroll.child(network_panel);
        }

        column.child(scroll)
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
            rgb(theme::text())
        } else {
            rgb(theme::muted())
        })
        .when(active, |item| item.bg(rgba(theme::accent_wash())))
        .when(!active, |item| {
            item.hover(|style| {
                style
                    .bg(rgba(theme::hover()))
                    .text_color(rgb(theme::text_soft()))
            })
        })
        .child(icons::icon(
            icon,
            16.,
            if active {
                theme::accent_soft()
            } else {
                theme::slate()
            },
        ))
        .child(label.to_string())
}
