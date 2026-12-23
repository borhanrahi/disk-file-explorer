//! Remote servers (FTP and SFTP): the connect prompt, the password and
//! server-key questions, and the sidebar section of remembered servers.

use gpui::{
    ClickEvent, Context, Div, FontWeight, ParentElement, Stateful, StatefulInteractiveElement,
    Styled, div, prelude::*, px, rgb, rgba,
};

use crate::app::{AppPage, ExplorerApp};
use crate::icons;
use crate::{theme, ui};

#[derive(Clone)]
pub(crate) struct RemoteAsk {
    pub(crate) question: dfe_vfs::RemoteQuestion,
    pub(crate) draft: String,
}

impl ExplorerApp {
    /// Remember a remote server once it lists cleanly, without a password.
    pub(crate) fn bookmark_remote(&mut self, path: &str) {
        if !dfe_vfs::is_remote_path(path) {
            return;
        }
        let base = dfe_vfs::settings::remote_base(path);
        if base.is_empty()
            || self
                .settings
                .remotes
                .iter()
                .any(|remote| remote.url == base)
        {
            return;
        }
        let label = base
            .split_once("://")
            .map(|(_, rest)| rest.to_string())
            .unwrap_or_else(|| base.clone());
        self.settings.bookmark_remote(&base, &label);
        dfe_vfs::settings::save(&self.settings);
    }

    /// Turn a listing error that carries a remote question into the modal
    /// that asks it, and bookmark servers that answered.
    pub(crate) fn check_remote_question(&mut self, cx: &mut Context<Self>) {
        let path = self.current_path();
        if dfe_vfs::is_remote_path(&path) && self.tab().error.is_none() {
            self.bookmark_remote(&path);
        }
        let Some(error) = self.tab().error.clone() else {
            return;
        };
        let Some(question) = dfe_vfs::RemoteQuestion::decode(&error) else {
            return;
        };
        if self
            .remote_ask
            .as_ref()
            .is_some_and(|ask| ask.question == question)
        {
            return;
        }
        self.remote_ask = Some(RemoteAsk {
            question,
            draft: String::new(),
        });
        cx.notify();
    }

    pub(crate) fn dismiss_remote_ask(&mut self, cx: &mut Context<Self>) {
        self.remote_ask = None;
        cx.notify();
    }

    /// Answer the pending question, then reload the folder that asked it.
    pub(crate) fn submit_remote_ask(&mut self, cx: &mut Context<Self>) {
        let Some(ask) = self.remote_ask.take() else {
            return;
        };
        match &ask.question {
            dfe_vfs::RemoteQuestion::Password { target, .. } => {
                dfe_vfs::remote::set_password(target, ask.draft.trim());
            }
            dfe_vfs::RemoteQuestion::UnknownKey {
                target,
                fingerprint,
                ..
            } => {
                if let Err(error) = dfe_vfs::sftp::trust_key(target, fingerprint) {
                    self.notice = Some(format!("Could not trust that key: {error}"));
                    cx.notify();
                    return;
                }
            }
        }
        let _ = self.tab_mut().load();
        self.refresh_visible();
        if self.tab().error.is_none() {
            self.notice = Some("Connected".to_string());
            let path = self.current_path();
            self.bookmark_remote(&path);
        } else {
            self.check_remote_question(cx);
        }
        cx.notify();
    }

    pub(crate) fn open_remote_connect(&mut self, cx: &mut Context<Self>) {
        self.remote_ask = None;
        self.remote_connect = Some(String::new());
        cx.notify();
    }

    pub(crate) fn dismiss_remote_connect(&mut self, cx: &mut Context<Self>) {
        self.remote_connect = None;
        cx.notify();
    }

    /// Navigate to the address typed in the connect prompt.
    pub(crate) fn submit_remote_connect(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.remote_connect.take() else {
            return;
        };
        let draft = draft.trim().to_string();
        if draft.is_empty() {
            return;
        }
        let url = if draft.contains("://") {
            draft
        } else {
            format!("sftp://{draft}")
        };
        self.page = AppPage::Explorer;
        self.remember_tab_page(AppPage::Explorer);
        self.navigate(url, cx);
    }

    pub(crate) fn remote_ask_modal(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(ask) = self.remote_ask.clone() else {
            return div().id("remote-ask-empty");
        };
        let (title, body, target, is_password) = match &ask.question {
            dfe_vfs::RemoteQuestion::Password { target, wrong } => (
                if *wrong {
                    "The password was refused"
                } else {
                    "This server needs a password"
                },
                "It is kept for this session only and never written to disk.".to_string(),
                target.clone(),
                true,
            ),
            dfe_vfs::RemoteQuestion::UnknownKey {
                target,
                algorithm,
                fingerprint,
            } => (
                "This server's key is new",
                format!(
                    "{algorithm} key with fingerprint {fingerprint}. Trust it and connect only if you know this server."
                ),
                target.clone(),
                false,
            ),
        };
        let dots = "•".repeat(ask.draft.chars().count().min(32));
        div()
            .id("remote-ask-scrim")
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
                this.dismiss_remote_ask(cx);
            }))
            .child(
                div()
                    .id("remote-ask-panel")
                    .w(px((self.window_width - 48.).min(460.)))
                    .rounded(px(theme::RADIUS_XL))
                    .border_1()
                    .border_color(rgba(theme::border_strong()))
                    .bg(rgb(theme::popover()))
                    .shadow_lg()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icons::icon(icons::EXTERNAL_LINK, 16., theme::accent()))
                            .child(
                                div()
                                    .font_family(theme::DISPLAY_FONT)
                                    .text_size(px(theme::FONT_HEADLINE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::text()))
                                    .child(title),
                            ),
                    )
                    .child(
                        div()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(theme::FONT_META))
                            .text_color(rgb(theme::muted()))
                            .child(target),
                    )
                    .child(
                        div()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::muted()))
                            .child(body),
                    )
                    .when(is_password, |panel| {
                        panel.child(
                            div()
                                .h(px(36.))
                                .px_3()
                                .rounded(px(theme::RADIUS_SM))
                                .border_1()
                                .border_color(rgba(theme::accent_alpha(0x66)))
                                .bg(rgb(theme::raised()))
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_size(px(theme::FONT_UI))
                                .child(if dots.is_empty() {
                                    div().text_color(rgb(theme::faint())).child("Password…")
                                } else {
                                    div().text_color(rgb(theme::text())).child(dots)
                                })
                                .child(div().w(px(1.)).h(px(14.)).bg(rgb(theme::accent_soft())))
                                .child(div().flex_1()),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .pt_2()
                            .child(div().flex_1())
                            .child(
                                ui::pill_button("remote-cancel", "Cancel", icons::X).on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.dismiss_remote_ask(cx);
                                    }),
                                ),
                            )
                            .child(
                                div()
                                    .id("remote-connect-go")
                                    .h(px(28.))
                                    .px_3()
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(rgb(theme::accent()))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .cursor_pointer()
                                    .text_size(px(theme::FONT_UI))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::on_accent()))
                                    .hover(|style| style.opacity(0.9))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.submit_remote_ask(cx);
                                    }))
                                    .child(if is_password { "Connect" } else { "Trust" }),
                            ),
                    ),
            )
    }

    pub(crate) fn remote_connect_modal(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(draft) = self.remote_connect.clone() else {
            return div().id("remote-connect-empty");
        };
        div()
            .id("remote-connect-scrim")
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
                this.dismiss_remote_connect(cx);
            }))
            .child(
                div()
                    .id("remote-connect-panel")
                    .w(px((self.window_width - 48.).min(500.)))
                    .rounded(px(theme::RADIUS_XL))
                    .border_1()
                    .border_color(rgba(theme::border_strong()))
                    .bg(rgb(theme::popover()))
                    .shadow_lg()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icons::icon(icons::EXTERNAL_LINK, 16., theme::accent()))
                            .child(
                                div()
                                    .font_family(theme::DISPLAY_FONT)
                                    .text_size(px(theme::FONT_HEADLINE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::text()))
                                    .child("Connect to a server"),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::muted()))
                            .child("Type an ftp:// or sftp:// address. No scheme means sftp://."),
                    )
                    .child(
                        div()
                            .h(px(36.))
                            .px_3()
                            .rounded(px(theme::RADIUS_SM))
                            .border_1()
                            .border_color(rgba(theme::accent_alpha(0x66)))
                            .bg(rgb(theme::raised()))
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_size(px(theme::FONT_UI))
                            .child(if draft.is_empty() {
                                div()
                                    .text_color(rgb(theme::faint()))
                                    .child("sftp://user@host:22/folder")
                            } else {
                                div().text_color(rgb(theme::text())).child(draft)
                            })
                            .child(div().w(px(1.)).h(px(14.)).bg(rgb(theme::accent_soft())))
                            .child(div().flex_1()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .pt_2()
                            .child(div().flex_1())
                            .child(
                                ui::pill_button("remote-connect-cancel", "Cancel", icons::X)
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.dismiss_remote_connect(cx);
                                    })),
                            )
                            .child(
                                div()
                                    .id("remote-connect-submit")
                                    .h(px(28.))
                                    .px_3()
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(rgb(theme::accent()))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .cursor_pointer()
                                    .text_size(px(theme::FONT_UI))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::on_accent()))
                                    .hover(|style| style.opacity(0.9))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.submit_remote_connect(cx);
                                    }))
                                    .child("Connect"),
                            ),
                    ),
            )
    }
}
