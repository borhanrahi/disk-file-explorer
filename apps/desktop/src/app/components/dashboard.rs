//! Dashboard: the drives, the junk, the apps and the disks at a glance.

use gpui::{
    ClickEvent, Context, Div, FontWeight, ParentElement, Styled, div, prelude::*, px, rgb, rgba,
};

use crate::app::{AppPage, ExplorerApp};
use crate::icons;
use crate::state::format_bytes;
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn open_dashboard(&mut self, cx: &mut Context<Self>) {
        self.set_page(AppPage::Dashboard, cx);
        self.ensure_apps(cx);
        self.start_junk_scan(cx);
        self.start_health_scan(cx);
    }

    /// A 0-100 summary of free space, drive wear and junk waiting to be
    /// cleaned, with a short label and the colour to draw it in.
    fn system_health(&self) -> (u8, &'static str, u32) {
        let mut score: i32 = 100;
        for drive in &self.drives {
            if drive.total_bytes == 0 {
                continue;
            }
            let free = drive.free_bytes as f64 / drive.total_bytes as f64;
            if free < 0.05 {
                score -= 25;
            } else if free < 0.10 {
                score -= 15;
            } else if free < 0.15 {
                score -= 8;
            }
        }
        for health in &self.drive_health {
            if health.critical_warning {
                score -= 20;
            }
            match health.life_remaining {
                Some(life) if life < 10 => score -= 20,
                Some(life) if life < 30 => score -= 10,
                _ => {}
            }
        }
        let junk: u64 = self.junk_stats.iter().map(|(_, _, size)| *size).sum();
        if junk > 20 * 1024 * 1024 * 1024 {
            score -= 20;
        } else if junk > 5 * 1024 * 1024 * 1024 {
            score -= 10;
        }
        let score = score.clamp(0, 100) as u8;
        let (label, tone) = match score {
            85..=100 => ("Excellent", theme::emerald()),
            65..=84 => ("Good", theme::emerald()),
            40..=64 => ("Needs attention", theme::amber()),
            _ => ("At risk", theme::rose()),
        };
        (score, label, tone)
    }

    pub(crate) fn dashboard_view(&mut self, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let junk_total: u64 = self.junk_stats.iter().map(|(_, _, size)| *size).sum();
        let junk_count = self.junk_stats.len();
        let (health_score, health_label, health_tone) = self.system_health();
        let mut biggest: Vec<(String, String, u64)> = self
            .apps
            .iter()
            .filter_map(|app| {
                let size = self
                    .app_sizes
                    .get(&app.id)
                    .copied()
                    .or(app.estimated_size)?;
                Some((app.id.clone(), app.name.clone(), size))
            })
            .collect();
        biggest.sort_by(|a, b| b.2.cmp(&a.2));
        biggest.truncate(6);
        let max = biggest
            .iter()
            .map(|(_, _, size)| *size)
            .next()
            .unwrap_or(1)
            .max(1);
        let apps_total: u64 = self
            .apps
            .iter()
            .filter_map(|app| self.app_sizes.get(&app.id).copied().or(app.estimated_size))
            .sum();

        div()
            .id("dashboard-page")
            .size_full()
            .overflow_y_scroll()
            .scrollbar_width(px(8.))
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .font_family(theme::DISPLAY_FONT)
                            .text_size(px(theme::FONT_DISPLAY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::text()))
                            .child("Dashboard"),
                    )
                    .child(
                        div()
                            .text_size(px(theme::FONT_META))
                            .text_color(rgb(theme::muted()))
                            .child(format!(
                                "{} drives \u{b7} {} apps \u{b7} everything at a glance",
                                self.drives.len(),
                                self.apps.len()
                            )),
                    ),
            )
            .when_some(self.low_disk_banner(), |page, banner| page.child(banner))
            .child(self.drive_cards(cx))
            .child(
                div()
                    .flex()
                    .gap_3()
                    .items_start()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .rounded(px(theme::RADIUS_LG))
                            .bg(rgb(theme::panel()))
                            .p_3()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(ui::section_label("BIGGEST PROGRAMS"))
                                    .child(div().flex_1())
                                    .child(
                                        ui::pill_button(
                                            "dashboard-apps",
                                            "Manage",
                                            icons::CHEVRON_RIGHT,
                                        )
                                        .on_click(
                                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                                this.set_page(AppPage::Uninstaller, cx)
                                            }),
                                        ),
                                    ),
                            )
                            .when(biggest.is_empty(), |card| {
                                card.child(
                                    div()
                                        .text_size(px(theme::FONT_UI))
                                        .text_color(rgb(theme::faint()))
                                        .child("No apps measured yet."),
                                )
                            })
                            .children(biggest.into_iter().enumerate().map(
                                |(index, (_, name, size))| {
                                    div()
                                        .id(("dashboard-app", index))
                                        .h(px(30.))
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(theme::FONT_UI))
                                                .text_color(rgb(theme::text_soft()))
                                                .child(name),
                                        )
                                        .child(
                                            div()
                                                .w(px(120.))
                                                .h(px(4.))
                                                .rounded_full()
                                                .overflow_hidden()
                                                .bg(rgba(theme::track()))
                                                .child(
                                                    div()
                                                        .h_full()
                                                        .rounded_full()
                                                        .bg(rgb(theme::accent()))
                                                        .w(gpui::relative(
                                                            size as f32 / max as f32,
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .w(px(80.))
                                                .text_right()
                                                .font_features(ui::tnum())
                                                .text_size(px(theme::FONT_META))
                                                .text_color(rgb(theme::muted()))
                                                .child(format_bytes(size)),
                                        )
                                },
                            ))
                            .child(
                                div()
                                    .pt_1()
                                    .text_size(px(theme::FONT_TINY))
                                    .text_color(rgb(theme::faint()))
                                    .child(format!("{} total", format_bytes(apps_total))),
                            ),
                    )
                    .child(
                        div()
                            .w(px(320.))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .rounded(px(theme::RADIUS_LG))
                                    .bg(rgb(theme::panel()))
                                    .p_3()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(ui::section_label("JUNK TO CLEAN"))
                                    .child(
                                        div()
                                            .font_family(theme::DISPLAY_FONT)
                                            .text_size(px(theme::FONT_HEADLINE))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .font_features(ui::tnum())
                                            .text_color(rgb(theme::text()))
                                            .child(format_bytes(junk_total)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(theme::FONT_TINY))
                                            .text_color(rgb(theme::faint()))
                                            .child(format!("{junk_count} rules to clean")),
                                    )
                                    .child(
                                        ui::pill_button(
                                            "dashboard-junk",
                                            "Open Junk Cleaner",
                                            icons::CHEVRON_RIGHT,
                                        )
                                        .on_click(
                                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                                this.open_junk_cleaner(cx)
                                            }),
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .rounded(px(theme::RADIUS_LG))
                                    .bg(rgb(theme::panel()))
                                    .p_3()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(ui::section_label("SYSTEM HEALTH"))
                                    .child(
                                        div()
                                            .flex()
                                            .items_end()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .font_family(theme::DISPLAY_FONT)
                                                    .text_size(px(34.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .font_features(ui::tnum())
                                                    .text_color(rgb(health_tone))
                                                    .child(format!("{health_score}")),
                                            )
                                            .child(
                                                div()
                                                    .pb_1()
                                                    .text_size(px(theme::FONT_META))
                                                    .text_color(rgb(theme::muted()))
                                                    .child(health_label),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .h(px(6.))
                                            .rounded_full()
                                            .overflow_hidden()
                                            .bg(rgba(theme::track()))
                                            .child(
                                                div()
                                                    .h_full()
                                                    .rounded_full()
                                                    .bg(rgb(health_tone))
                                                    .w(gpui::relative(health_score as f32 / 100.)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(theme::FONT_TINY))
                                            .text_color(rgb(theme::faint()))
                                            .child("From free space, drive wear and junk waiting"),
                                    ),
                            ),
                    ),
            )
            .child(self.drive_health_card(cx))
    }
}
