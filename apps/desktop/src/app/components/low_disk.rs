//! Low disk warning: the Settings card, the Dashboard notice and the
//! background watcher that raises a tray notification once per drive a day.

use std::collections::BTreeMap;
use std::sync::Once;
use std::time::Duration;

use gpui::{
    ClickEvent, Context, Div, FontWeight, ParentElement, StatefulInteractiveElement, Styled, div,
    prelude::*, px, rgb, rgba,
};

use super::nearby::nearby_card;
use crate::app::ExplorerApp;
use crate::{icons, theme, ui};

const FIRST_LOOK: Duration = Duration::from_secs(60);
const EVERY_FIVE_MINUTES: Duration = Duration::from_secs(5 * 60);

/// Start the process-wide watcher once. The first look is a minute after
/// launch, then every five minutes; nothing it does may reach the window.
pub(crate) fn start_low_disk_watch() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("dfe-lowdisk".to_string())
            .spawn(|| {
                std::thread::sleep(FIRST_LOOK);
                let mut told = BTreeMap::new();
                loop {
                    low_disk_tick(&mut told);
                    std::thread::sleep(EVERY_FIVE_MINUTES);
                }
            });
        let _ = spawned;
    });
}

fn low_disk_tick(told: &mut BTreeMap<String, String>) {
    let percent = dfe_vfs::settings::load().low_disk_percent();
    if percent == 0 {
        return;
    }
    let low = dfe_vfs::find_low_drives(percent);
    if low.is_empty() {
        return;
    }
    let today = dfe_vfs::low_disk::local_day_today();
    let store = dfe_vfs::low_disk::notified_path();
    // A notification while the user is already looking at the app adds
    // nothing, and does not use up today's one.
    let can_notify = !dfe_vfs::low_disk::app_window_is_foreground();
    let _ = dfe_vfs::low_disk::handle_low_drives(
        &low,
        &today,
        can_notify,
        store.as_deref(),
        told,
        |row| {
            let (title, body) = dfe_vfs::low_disk_message(row);
            crate::tray::notify(&title, &body)
        },
    );
}

impl ExplorerApp {
    /// The settings.json card choosing Off, 5%, 10% or 15%.
    pub(crate) fn low_disk_card(&mut self, cx: &mut Context<Self>) -> Div {
        let current = self.settings.low_disk_percent();
        let choices = [(0u8, "Off"), (5, "5%"), (10, "10%"), (15, "15%")];
        nearby_card(
            icons::HARD_DRIVE,
            crate::i18n::t("settings-low-disk"),
            "Show a tray notification when a fixed drive is running low. Volumes under 8 GB are ignored, and a drive with 100 GB or more free is never flagged. Checks every five minutes, at most one notification per drive a day, and none while this window is in front.",
            div()
                .flex()
                .items_center()
                .gap_2()
                .children(choices.into_iter().map(|(value, label)| {
                    ui::pill_button(("low-disk-choice", value as usize), label, icons::CHECK)
                        .when(current == value, |button| {
                            button.bg(rgba(theme::accent_wash()))
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_low_disk_warning(value, cx);
                        }))
                }))
                .into_any_element(),
        )
    }

    pub(crate) fn set_low_disk_warning(&mut self, value: u8, cx: &mut Context<Self>) {
        self.settings.set_low_disk_warning(value);
        dfe_vfs::settings::save(&self.settings);
        cx.notify();
    }

    /// The Dashboard notice for when the window is already open, since the
    /// watcher stays quiet then.
    pub(crate) fn low_disk_banner(&self) -> Option<Div> {
        let low = dfe_vfs::low_drives_from_cached(&self.drives, self.settings.low_disk_percent());
        if low.is_empty() {
            return None;
        }
        Some(
            div()
                .rounded(px(theme::RADIUS_LG))
                .bg(rgb(theme::raised()))
                .border_1()
                .border_color(rgba(theme::border()))
                .p_3()
                .flex()
                .items_start()
                .gap_3()
                .child(
                    div()
                        .size(px(32.))
                        .flex_none()
                        .rounded(px(theme::RADIUS_MD))
                        .bg(rgba(theme::accent_wash()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icons::icon(icons::SHIELD_ALERT, 16., theme::amber())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(theme::FONT_TITLE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::text()))
                                .child("Low disk space"),
                        )
                        .children(low.iter().map(|row| {
                            let (_, body) = dfe_vfs::low_disk_message(row);
                            div()
                                .text_size(px(theme::FONT_META))
                                .text_color(rgb(theme::muted()))
                                .child(body)
                        })),
                ),
        )
    }
}
