//! Junk Cleaner: rule-driven Deep Clean with measured previews, safe guards
//! and per-job progress.

use std::sync::atomic::Ordering;

use gpui::{
    Animation, AnimationExt, millis, relative,
    ClickEvent, Context, Div, FontWeight, ParentElement, Styled, div, prelude::*, px, rgb, rgba,
};

use crate::app::{AppPage, ExplorerApp};
use crate::icons;
use crate::state::format_bytes;
use crate::{theme, ui};

const GROUPS: [(&str, &str); 6] = [
    ("system", "Windows system"),
    ("apps", "Application caches"),
    ("browsers", "Browser data"),
    ("dev", "Developer caches"),
    ("traces", "Usage traces"),
    ("custom", "Custom & imported"),
];

fn category_group(category: &str) -> &'static str {
    match category {
        "system" => "system",
        "apps" => "apps",
        "browsers" => "browsers",
        "dev" => "dev",
        "traces" => "traces",
        _ => "custom",
    }
}

impl ExplorerApp {
    pub(crate) fn open_junk_cleaner(&mut self, cx: &mut Context<Self>) {
        self.set_page(AppPage::JunkCleaner, cx);
        self.start_junk_scan(cx);
    }

    pub(crate) fn junk_cleaner_view(&mut self, cx: &mut Context<Self>) -> Div {
        let visible: Vec<&dfe_vfs::clean::ScannedRule> = self
            .clean_rules
            .iter()
            .filter(|entry| entry.scan.applicable || entry.scan.size > 0)
            .collect();
        let visible_count = visible.len();
        let visible_items: u64 = visible.iter().map(|entry| entry.scan.items).sum();
        let total: u64 = visible.iter().map(|entry| entry.scan.size).sum();
        let bin_selected = self.junk_selected.contains(crate::app::RECYCLE_BIN);
        let selected_total: u64 = visible
            .iter()
            .filter(|entry| self.junk_selected.contains(&entry.rule.id))
            .map(|entry| entry.scan.size)
            .sum::<u64>()
            + if bin_selected { self.recycle_size } else { 0 };
        let selected_count = visible
            .iter()
            .filter(|entry| self.junk_selected.contains(&entry.rule.id))
            .count()
            + if bin_selected { 1 } else { 0 };
        let scanning = self.junk_scanning;
        let deep_armed = self.deep_armed;
        let elevated = dfe_vfs::is_elevated();

        let mut list = div()
            .id("junk-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll().scrollbar_width(px(8.))
            .flex()
            .flex_col()
            .gap_3()
            .pb_3();

        for (group_index, (kind, title)) in GROUPS.iter().enumerate() {
            let rows: Vec<&dfe_vfs::clean::ScannedRule> = visible
                .iter()
                .filter(|entry| category_group(&entry.rule.category) == *kind)
                .copied()
                .collect();
            if rows.is_empty() {
                continue;
            }
            let group_total: u64 = rows.iter().map(|entry| entry.scan.size).sum();
            let all_selected = rows
                .iter()
                .all(|entry| self.junk_selected.contains(&entry.rule.id));
            let group_ids: Vec<String> = rows.iter().map(|entry| entry.rule.id.clone()).collect();

            let mut card = div()
                .rounded(px(theme::RADIUS_LG))
                .bg(rgb(theme::panel()))
                .p_3()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .h(px(30.))
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id(("junk-group", group_index))
                                .size(px(16.))
                                .rounded(px(theme::RADIUS_XS))
                                .border_1()
                                .border_color(if all_selected {
                                    rgb(theme::accent())
                                } else {
                                    rgba(theme::border_strong())
                                })
                                .bg(if all_selected {
                                    rgb(theme::accent())
                                } else {
                                    rgba(0x00000000)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let all = paths_selected(&this.junk_selected, &group_ids);
                                    for id in &group_ids {
                                        if all {
                                            this.junk_selected.remove(id);
                                        } else {
                                            this.junk_selected.insert(id.clone());
                                        }
                                    }
                                    this.note_open_selection(cx);
                                }))
                                .when(all_selected, |check| {
                                    check.child(icons::icon(
                                        icons::CHECK,
                                        11.,
                                        theme::on_accent(),
                                    ))
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(theme::FONT_UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::text()))
                                .child(*title),
                        )
                        .child(div().flex_1())
                        .child(
                            div()
                                .font_features(ui::tnum())
                                .text_size(px(theme::FONT_TINY))
                                .text_color(rgb(theme::faint()))
                                .child(format_bytes(group_total)),
                        ),
                );

            for (row_index, entry) in rows.into_iter().enumerate() {
                let rule_id = entry.rule.id.clone();
                let checked = self.junk_selected.contains(&rule_id);
                let toggle = rule_id.clone();
                let safe = entry.rule.safe;
                let needs_admin = entry.scan.needs_admin;
                let locked = entry.scan.locked;
                let denied = entry.scan.denied;
                let size = entry.scan.size;
                let name = entry.rule.name.clone();
                let description = entry.rule.description.clone();
                let icon = if *kind == "system" {
                    icons::HARD_DRIVE
                } else {
                    icons::TRASH_2
                };
                card = card.child(
                    div()
                        .id(("junk-row", group_index * 1000 + row_index))
                        .min_h(px(44.))
                        .py_1()
                        .px_2()
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .gap_3()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgba(theme::hover())))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if !this.junk_selected.remove(&toggle) {
                                this.junk_selected.insert(toggle.clone());
                            }
                            this.note_open_selection(cx);
                        }))
                        .child(
                            div()
                                .size(px(16.))
                                .flex_none()
                                .rounded(px(theme::RADIUS_XS))
                                .border_1()
                                .border_color(if checked {
                                    rgb(theme::accent())
                                } else {
                                    rgba(theme::border_strong())
                                })
                                .bg(if checked {
                                    rgb(theme::accent())
                                } else {
                                    rgba(0x00000000)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(checked, |check| {
                                    check.child(icons::icon(
                                        icons::CHECK,
                                        11.,
                                        theme::on_accent(),
                                    ))
                                }),
                        )
                        .child(icons::icon(icon, 14., theme::slate()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::FONT_UI))
                                        .text_color(rgb(theme::text_soft()))
                                        .child(name),
                                )
                                .when(!description.is_empty(), |column| {
                                    column.child(
                                        div()
                                            .truncate()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::FONT_TINY))
                                            .text_color(rgb(theme::faint()))
                                            .child(description),
                                    )
                                }),
                        )
                        .when(needs_admin, |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .rounded_full()
                                    .px_1p5()
                                    .py_0p5()
                                    .text_size(px(theme::FONT_TINY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .bg(rgb(theme::folder_amber()))
                                    .text_color(rgb(theme::on_folder_amber()))
                                    .child("Admin"),
                            )
                        })
                        .when(locked > 0, |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .rounded_full()
                                    .px_1p5()
                                    .py_0p5()
                                    .text_size(px(theme::FONT_TINY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .bg(rgb(theme::folder_amber()))
                                    .text_color(rgb(theme::on_folder_amber()))
                                    .child(format!("{locked} locked")),
                            )
                        })
                        .when(denied > 0, |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .rounded_full()
                                    .px_1p5()
                                    .py_0p5()
                                    .text_size(px(theme::FONT_TINY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .bg(rgb(theme::folder_rose()))
                                    .text_color(rgb(theme::on_folder_rose()))
                                    .child(format!("{denied} denied")),
                            )
                        })
                        .child(
                            div()
                                .flex_none()
                                .rounded_full()
                                .px_1p5()
                                .py_0p5()
                                .text_size(px(theme::FONT_TINY))
                                .font_weight(FontWeight::MEDIUM)
                                .bg(rgb(if safe {
                                    theme::folder_mint()
                                } else {
                                    theme::folder_amber()
                                }))
                                .text_color(rgb(if safe {
                                    theme::on_folder_mint()
                                } else {
                                    theme::on_folder_amber()
                                }))
                                .child(if safe { "Safe" } else { "Advanced" }),
                        )
                        .child(
                            div()
                                .w(px(78.))
                                .flex_none()
                                .text_right()
                                .font_features(ui::tnum())
                                .text_size(px(theme::FONT_META))
                                .text_color(rgb(theme::muted()))
                                .child(format_bytes(size)),
                        ),
                );
            }
            list = list.child(card);
        }

        let bin_checked = self.junk_selected.contains(crate::app::RECYCLE_BIN);
        list = list.child(
            div()
                .id("junk-recycle")
                .rounded(px(theme::RADIUS_LG))
                .bg(rgb(theme::panel()))
                .p_3()
                .flex()
                .items_center()
                .gap_3()
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::raised_hover())))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    let key = crate::app::RECYCLE_BIN.to_string();
                    if !this.junk_selected.remove(&key) {
                        this.junk_selected.insert(key);
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .size(px(16.))
                        .flex_none()
                        .rounded(px(theme::RADIUS_XS))
                        .border_1()
                        .border_color(if bin_checked {
                            rgb(theme::accent())
                        } else {
                            rgba(theme::border_strong())
                        })
                        .bg(if bin_checked {
                            rgb(theme::accent())
                        } else {
                            rgba(0x00000000)
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(bin_checked, |check| {
                            check.child(icons::icon(icons::CHECK, 11., theme::on_accent()))
                        }),
                )
                .child(icons::icon(icons::TRASH_2, 14., theme::slate()))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(theme::FONT_UI))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::text()))
                        .child("Recycle Bin"),
                )
                .child(
                    div()
                        .font_features(ui::tnum())
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::muted()))
                        .child(format_bytes(self.recycle_size)),
                ),
        );

        if visible.is_empty() && !scanning {
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .py_8()
                    .text_size(px(theme::FONT_BODY))
                    .text_color(rgb(theme::faint()))
                    .child(icons::icon(icons::TRASH_2, 24., theme::faint()))
                    .child("Nothing to clean right now."),
            );
        }

        let mut page = div()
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
                                    .text_color(rgb(theme::text()))
                                    .truncate()
                                    .child("Junk Cleaner"),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::FONT_BODY))
                                    .text_color(rgb(theme::muted()))
                                    .child(format!(
                                        "{} rules · {} reclaimable · {} selected · {} protected",
                                        visible_count,
                                        format_bytes(total),
                                        format_bytes(selected_total),
                                        self.clean_exclusions
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_none()
                            .when(!elevated, |row| {
                                row.child(
                                    div()
                                        .id("junk-admin")
                                        .h(px(28.))
                                        .px_3()
                                        .rounded_full()
                                        .border_1()
                                        .border_color(rgba((theme::accent() << 8) | 0x66))
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_size(px(theme::FONT_UI))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(theme::accent()))
                                        .cursor_pointer()
                                        .hover(|style| style.bg(rgb(theme::raised_hover())))
                                        .active(|style| style.opacity(0.8))
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            if this.just_activated() {
                                                return;
                                            }
                                            this.restart_elevated(cx)
                                        }))
                                        .child(icons::icon(icons::SHIELD_ALERT, 13., theme::accent()))
                                        .child("Run as administrator"),
                                )
                            })
                            .child(
                                ui::pill_button("junk-analyze", "Analyze", icons::ROTATE_CW).on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.deep_armed = false;
                                        this.start_junk_scan(cx);
                                    }),
                                ),
                            )
                            .child(
                                ui::pill_button("junk-wipe", "Wipe free space", icons::HARD_DRIVE)
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.wipe_free_space(cx);
                                    })),
                            )
                            .child(
                                ui::pill_button(
                                    "junk-restore-point",
                                    "Restore point",
                                    icons::SHIELD_ALERT,
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.create_clean_restore_point(cx);
                                })),
                            )
                            .child(
                                div()
                                    .id("junk-clean")
                                    .h(px(28.))
                                    .px_4()
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_size(px(theme::FONT_UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .when(selected_count > 0, |button| {
                                        button
                                            .bg(rgb(theme::accent()))
                                            .text_color(rgb(theme::on_accent()))
                                            .cursor_pointer()
                                            .hover(|style| style.opacity(0.9))
                                            .active(|style| style.opacity(0.8))
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _, cx| {
                                                    this.deep_armed = false;
                                                    this.clean_selected_junk(cx);
                                                },
                                            ))
                                    })
                                    .when(selected_count == 0, |button| {
                                        button
                                            .bg(rgba(theme::border_soft()))
                                            .text_color(rgb(theme::faint()))
                                    })
                                    .child(icons::icon(
                                        icons::TRASH_2,
                                        13.,
                                        if selected_count > 0 {
                                            theme::on_accent()
                                        } else {
                                            theme::faint()
                                        },
                                    ))
                                    .child(format!("Clean ({selected_count})")),
                            )
                            .child(
                                div()
                                    .id("junk-deep")
                                    .h(px(28.))
                                    .px_4()
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_size(px(theme::FONT_UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .when(deep_armed, |button| {
                                        button
                                            .bg(rgb(theme::rose()))
                                            .text_color(rgb(0xffffff))
                                            .hover(|style| style.opacity(0.9))
                                    })
                                    .when(!deep_armed, |button| {
                                        button
                                            .border_1()
                                            .border_color(rgba((theme::rose() << 8) | 0x40))
                                            .text_color(rgb(theme::rose()))
                                            .hover(|style| style.bg(rgb(theme::folder_rose())))
                                    })
                                    .active(|style| style.opacity(0.8))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.deep_clean(cx);
                                    }))
                                    .child(icons::icon(
                                        icons::TRASH_2,
                                        13.,
                                        if deep_armed {
                                            0xffffff
                                        } else {
                                            theme::rose()
                                        },
                                    ))
                                    .child(if deep_armed {
                                        "Confirm deep clean"
                                    } else {
                                        "Deep Clean"
                                    }),
                            ),
                    ),
            )
            .when(deep_armed, |page| {
                page.child(
                    div()
                        .rounded(px(theme::RADIUS_SM))
                        .bg(rgb(theme::folder_rose()))
                        .px_3()
                        .py_2()
                        .flex()
                        .items_start()
                        .gap_2()
                        .child(icons::icon(icons::SHIELD_ALERT, 14., theme::on_folder_rose()))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_size(px(theme::FONT_UI))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme::on_folder_rose()))
                                        .child("Confirm the deep clean"),
                                )
                                .child(
                                    div()
                                        .text_size(px(theme::FONT_META))
                                        .text_color(rgb(theme::on_folder_rose()))
                                        .opacity(0.85)
                                        .child("Everything except app and browser data is selected. Uncheck what you want to keep. This also empties the Recycle Bin."),
                                ),
                        ),
                )
            })
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        ui::pill_button("junk-recommended", "Recommended", icons::CHECK)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                let mut recommended: std::collections::HashSet<String> = this
                                    .clean_rules
                                    .iter()
                                    .filter(|entry| {
                                        (entry.scan.applicable || entry.scan.size > 0)
                                            && entry.rule.safe
                                    })
                                    .map(|entry| entry.rule.id.clone())
                                    .collect();
                                recommended.insert(crate::app::RECYCLE_BIN.to_string());
                                this.junk_selected = recommended;
                                this.note_open_selection(cx);
                            })),
                    )
                    .child(
                        ui::pill_button("junk-all", "Select all", icons::CHECK).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.junk_selected = this
                                    .clean_rules
                                    .iter()
                                    .filter(|entry| {
                                        entry.scan.applicable || entry.scan.size > 0
                                    })
                                    .map(|entry| entry.rule.id.clone())
                                    .collect();
                                this.junk_selected.insert(crate::app::RECYCLE_BIN.to_string());
                                this.note_open_selection(cx);
                            }),
                        ),
                    )
                    .child(
                        ui::pill_button("junk-none", "Clear", icons::X).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.junk_selected.clear();
                                cx.notify();
                            }),
                        ),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::faint()))
                            .child(if scanning {
                                "Scanning…".to_string()
                            } else {
                                format!("{} rules · {} items found", visible_count, visible_items)
                            }),
                    ),
            );
        if let Some(progress) = &self.junk_progress {
            page = page.child(self.cleaning_panel(progress, cx));
        } else if self.junk_scanning && visible.is_empty() {
            page = page.child(self.scanning_panel(cx));
        } else {
            page = page.child(list);
        }
        page
    }

    fn scanning_panel(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_4()
            .child(
                div()
                    .with_animation(
                        "junk-scan-pulse",
                        Animation::new(millis(900)).repeat(),
                        |icon, delta| icon.opacity(0.45 + 0.55 * delta),
                    )
                    .child(icons::icon(icons::SEARCH, 34., theme::accent())),
            )
            .child(
                div()
                    .text_size(px(theme::FONT_HEADLINE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::text()))
                    .child("Scanning for junk…"),
            )
            .child(
                div()
                    .text_size(px(theme::FONT_BODY))
                    .text_color(rgb(theme::muted()))
                    .child("Measuring every rule · temp, caches, logs and app data"),
            )
            .child(
                div()
                    .w(px(420.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(GROUPS.iter().map(|(kind, title)| {
                        div()
                            .h(px(34.))
                            .px_3()
                            .rounded(px(theme::RADIUS_SM))
                            .bg(rgb(theme::panel()))
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icons::icon(
                                if *kind == "system" {
                                    icons::HARD_DRIVE
                                } else {
                                    icons::TRASH_2
                                },
                                13.,
                                theme::faint(),
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(theme::FONT_META))
                                    .text_color(rgb(theme::muted()))
                                    .child(*title),
                            )
                            .child(
                                div()
                                    .w(px(54.))
                                    .h(px(8.))
                                    .rounded_full()
                                    .bg(rgba(theme::track())),
                            )
                    })),
            )
            .child(
                div()
                    .id("junk-scan-cancel")
                    .h(px(28.))
                    .px_4()
                    .rounded_full()
                    .border_1()
                    .border_color(rgba(theme::border_strong()))
                    .flex()
                    .items_center()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::text_soft()))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::raised_hover())))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cancel_junk_scan(cx)
                    }))
                    .child("Cancel scan"),
            )
    }

    fn cleaning_panel(&self, status: &dfe_vfs::clean::JobStatus, cx: &mut Context<Self>) -> Div {
        let progress = &status.progress;
        let total = progress.total.load(Ordering::Relaxed);
        let freed = progress.freed.load(Ordering::Relaxed);
        let removed = progress.removed.load(Ordering::Relaxed);
        let failed = progress.failed.load(Ordering::Relaxed);
        let index = status.rule_index.load(Ordering::Relaxed);
        let count = status.rule_count.load(Ordering::Relaxed);
        let cancelled = status.is_cancelled();
        let current = match (status.current_name(), count) {
            (Some(name), count) if count > 0 => {
                format!("Rule {} of {}: {}", index + 1, count, name)
            }
            (Some(name), _) => name,
            (None, _) => "Preparing the job…".to_string(),
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_4()
            .child(
                div()
                    .with_animation(
                        "junk-clean-pulse",
                        Animation::new(millis(700)).repeat(),
                        |icon, delta| icon.opacity(0.45 + 0.55 * delta),
                    )
                    .child(icons::icon(icons::TRASH_2, 34., theme::rose())),
            )
            .child(
                div()
                    .text_size(px(theme::FONT_HEADLINE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::text()))
                    .child("Cleaning…"),
            )
            .child(
                div()
                    .text_size(px(theme::FONT_BODY))
                    .text_color(rgb(theme::muted()))
                    .child(current),
            )
            .child(
                div()
                    .w(px(420.))
                    .h(px(10.))
                    .rounded_full()
                    .overflow_hidden()
                    .bg(rgba(theme::track()))
                    .child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(rgb(theme::accent()))
                            .w(relative(progress.ratio())),
                    ),
            )
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .font_features(ui::tnum())
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::muted()))
                    .child(format!(
                        "{} of {} · {} items removed · {} skipped",
                        format_bytes(freed),
                        format_bytes(total),
                        removed,
                        failed
                    )),
            )
            .child(
                div()
                    .id("junk-clean-cancel")
                    .h(px(28.))
                    .px_4()
                    .rounded_full()
                    .border_1()
                    .border_color(rgba(theme::border_strong()))
                    .flex()
                    .items_center()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::text_soft()))
                    .when(!cancelled, |button| {
                        button
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(theme::raised_hover())))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.cancel_junk_clean(cx)
                            }))
                    })
                    .child(if cancelled {
                        "Stopping after this rule…"
                    } else {
                        "Cancel after this rule"
                    }),
            )
    }

    fn note_open_selection(&mut self, cx: &mut Context<Self>) {
        if self.open_apps.is_empty() {
            cx.notify();
            return;
        }
        let mut busy: Vec<&'static str> = self
            .clean_rules
            .iter()
            .filter(|entry| self.junk_selected.contains(&entry.rule.id))
            .filter_map(|entry| dfe_vfs::clean::rule_running_app(&entry.rule))
            .filter(|app| self.open_apps.iter().any(|open| open == app))
            .collect();
        busy.sort_unstable();
        busy.dedup();
        if !busy.is_empty() {
            self.notice = Some(format!(
                "{} is open - close it or its files will be skipped",
                busy.join(" and ")
            ));
        }
        cx.notify();
    }

    pub(crate) fn deep_clean(&mut self, cx: &mut Context<Self>) {
        if !self.deep_armed {
            self.deep_armed = true;
            self.junk_selected = self
                .clean_rules
                .iter()
                .filter(|entry| {
                    (entry.scan.applicable || entry.scan.size > 0)
                        && dfe_vfs::clean::rule_running_app(&entry.rule).is_none()
                })
                .map(|entry| entry.rule.id.clone())
                .collect();
            self.junk_selected.insert(crate::app::RECYCLE_BIN.to_string());
            self.note_open_selection(cx);
            return;
        }
        self.deep_armed = false;
        self.clean_selected_junk(cx);
    }

    /// Ask Windows for a restore point before cleaning: one UAC prompt, then
    /// the elevated helper makes the checkpoint in the background.
    pub(crate) fn create_clean_restore_point(&mut self, cx: &mut Context<Self>) {
        self.notice = Some("Creating a restore point…".to_string());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let created = cx
                .background_spawn(async {
                    let Ok(exe) = std::env::current_exe() else {
                        return false;
                    };
                    dfe_vfs::run_elevated(
                        &exe.to_string_lossy(),
                        &[
                            "--restore-point".to_string(),
                            "RustEx before cleaning".to_string(),
                        ],
                    )
                })
                .await;
            this.update(cx, |this, cx| {
                this.notice = Some(if created {
                    "Restore point created".to_string()
                } else {
                    "Restore point was not created".to_string()
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

fn paths_selected(selected: &std::collections::HashSet<String>, paths: &[String]) -> bool {
    !paths.is_empty() && paths.iter().all(|path| selected.contains(path))
}
