//! Saved sessions: keep the open tabs under a name and bring them back later.

use gpui::{
    ClickEvent, Context, Div, FontWeight, ParentElement, Stateful, StatefulInteractiveElement,
    Styled, div, prelude::*, px, rgb, rgba,
};

use crate::app::ExplorerApp;
use crate::icons;
use crate::state::format_date;
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn save_named_session(&mut self, cx: &mut Context<Self>) {
        let name = self.session_name.trim().to_string();
        if name.is_empty() {
            self.notice = Some("Type a name for the session first".to_string());
            cx.notify();
            return;
        }
        let snapshot = self.session_snapshot();
        self.settings.save_session_as(&name, snapshot);
        dfe_vfs::settings::save(&self.settings);
        self.notice = Some(format!("Saved session \"{name}\""));
        self.session_name.clear();
        cx.notify();
    }

    pub(crate) fn delete_named_session(&mut self, name: &str, cx: &mut Context<Self>) {
        self.settings.delete_session(name);
        dfe_vfs::settings::save(&self.settings);
        self.notice = Some(format!("Deleted session \"{name}\""));
        cx.notify();
    }

    pub(crate) fn sessions_modal(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let current = self.session_snapshot();
        let open_tabs = current.tabs.len() + current.secondary.len();
        let name = self.session_name.clone();
        let sessions: Vec<(String, dfe_vfs::settings::SavedSession)> = self
            .settings
            .sessions
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();

        let mut list = div()
            .id("sessions-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scrollbar_width(px(8.))
            .flex()
            .flex_col()
            .gap_1();

        for (index, (label, session)) in sessions.iter().enumerate() {
            let tabs = session.tabs.len() + session.secondary.len();
            let when = format_date(Some(session.saved_at.saturating_mul(1000)));
            let restore_name = label.clone();
            let delete_name = label.clone();
            let saved = session.clone();
            list = list.child(
                div()
                    .id(("session-row", index))
                    .h(px(48.))
                    .px_3()
                    .rounded(px(theme::RADIUS_MD))
                    .border_1()
                    .border_color(rgba(theme::border_soft()))
                    .bg(rgb(theme::raised()))
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(icons::icon(icons::ARCHIVE, 16., theme::accent()))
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
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::text()))
                                    .child(label.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::FONT_TINY))
                                    .text_color(rgb(theme::faint()))
                                    .child(format!("{tabs} tab(s) · saved {when}")),
                            ),
                    )
                    .child(
                        div()
                            .id(("session-restore", index))
                            .h(px(28.))
                            .px_2()
                            .rounded(px(theme::RADIUS_SM))
                            .border_1()
                            .border_color(rgba(theme::accent_alpha(0x40)))
                            .bg(rgba(theme::accent_wash()))
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .text_size(px(theme::FONT_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::accent_soft()))
                            .hover(|style| style.bg(rgba(theme::accent_alpha(0x26))))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.restore_saved_session(&saved, cx);
                                this.notice = Some(format!("Restored session \"{restore_name}\""));
                                cx.notify();
                            }))
                            .child(icons::icon(icons::ROTATE_CW, 12., theme::accent_soft()))
                            .child("Restore"),
                    )
                    .child(
                        ui::icon_button(("session-delete", index), icons::TRASH_2, false).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.delete_named_session(&delete_name, cx);
                            }),
                        ),
                    ),
            );
        }
        if sessions.is_empty() {
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .py_8()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::faint()))
                    .child(icons::icon(icons::ARCHIVE, 22., theme::faint()))
                    .child("No saved sessions yet"),
            );
        }

        let can_save = !name.trim().is_empty();
        div()
            .id("sessions-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme::scrim()))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.sessions_open = false;
                cx.notify();
            }))
            .child(
                div()
                    .id("sessions-panel")
                    .w(px((self.window_width - 48.).min(600.)))
                    .h(px((self.window_height - 96.).min(520.)))
                    .rounded(px(theme::RADIUS_XL))
                    .border_1()
                    .border_color(rgba(theme::border_strong()))
                    .bg(rgb(theme::popover()))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                    .child(
                        div()
                            .h(px(52.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_4()
                            .border_b_1()
                            .border_color(rgba(theme::border_soft()))
                            .child(icons::icon(icons::ARCHIVE, 16., theme::accent()))
                            .child(
                                div()
                                    .font_family(theme::DISPLAY_FONT)
                                    .text_size(px(theme::FONT_HEADLINE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::text()))
                                    .child("Sessions"),
                            )
                            .child(div().flex_1())
                            .child(
                                div()
                                    .id("sessions-close")
                                    .size(px(26.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgba(theme::hover_strong())))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.sessions_open = false;
                                        cx.notify();
                                    }))
                                    .child(icons::icon(icons::X, 13., theme::muted())),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .p_3()
                            .border_b_1()
                            .border_color(rgba(theme::border_soft()))
                            .child(
                                div()
                                    .text_size(px(theme::FONT_LABEL))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::faint()))
                                    .child(format!(
                                        "SAVE THE {open_tabs} OPEN TAB(S) AS A SESSION"
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .h(px(34.))
                                            .px_3()
                                            .rounded(px(theme::RADIUS_SM))
                                            .border_1()
                                            .border_color(rgba(if can_save {
                                                theme::accent_alpha(0x66)
                                            } else {
                                                theme::border()
                                            }))
                                            .bg(rgb(theme::raised()))
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .text_size(px(theme::FONT_UI))
                                            .child(if can_save {
                                                div().child(name.clone())
                                            } else {
                                                div()
                                                    .text_color(rgb(theme::faint()))
                                                    .child("Session name…")
                                            })
                                            .child(
                                                div()
                                                    .w(px(1.))
                                                    .h(px(14.))
                                                    .bg(rgb(theme::accent_soft())),
                                            )
                                            .child(div().flex_1()),
                                    )
                                    .child(
                                        div()
                                            .id("session-save")
                                            .h(px(34.))
                                            .px_4()
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(if can_save {
                                                rgb(theme::accent())
                                            } else {
                                                rgb(theme::raised_hover())
                                            })
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .cursor_pointer()
                                            .text_size(px(theme::FONT_UI))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if can_save {
                                                rgb(theme::on_accent())
                                            } else {
                                                rgb(theme::faint())
                                            })
                                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                this.save_named_session(cx);
                                            }))
                                            .child("Save"),
                                    ),
                            ),
                    )
                    .child(div().flex_1().min_h_0().p_3().flex().flex_col().child(list))
                    .child(
                        div()
                            .h(px(32.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_4()
                            .border_t_1()
                            .border_color(rgba(theme::border_soft()))
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::faint()))
                            .child("The open tabs come back automatically on the next launch")
                            .child(div().flex_1())
                            .child(ui::kbd("enter"))
                            .child("save")
                            .child(ui::kbd("esc"))
                            .child("close"),
                    ),
            )
    }
}
