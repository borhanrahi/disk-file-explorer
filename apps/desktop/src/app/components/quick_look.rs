//! Space-bar quick look: text preview plus a readable metadata card.

use dfe_core::{EntryInfo, EntryKind};
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, ParentElement, Stateful, Styled, div,
    prelude::*, px, relative, rgb, rgba,
};

use crate::app::{ExplorerApp, QuickLook, QuickLookBody};
use crate::icons;
use crate::state::format_bytes;
use crate::{theme, ui};

impl ExplorerApp {
    pub(crate) fn open_quick_look(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry().cloned() else {
            return;
        };
        let body = quick_look_body(&entry);
        self.quick_look = Some(QuickLook { entry, body });
        cx.notify();
    }

    pub(crate) fn quick_look_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(look) = self.quick_look.clone() else {
            return div().id("quick-look-empty");
        };
        let entry = look.entry.clone();
        let body: AnyElement = match &look.body {
            QuickLookBody::Text(text) => div()
                .id("quick-look-text")
                .size_full()
                .overflow_y_scroll().scrollbar_width(px(8.))
                .p_4()
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::FONT_META))
                .line_height(relative(1.55))
                .text_color(rgb(theme::TEXT_SOFT))
                .whitespace_normal()
                .child(text.clone())
                .into_any_element(),
            QuickLookBody::Folder => quick_look_note(
                icons::FOLDER_OPEN,
                theme::AMBER,
                "Folder",
                "Open it to browse its contents.",
            ),
            QuickLookBody::Binary => quick_look_note(
                ui::entry_icon(&entry),
                ui::entry_color(&entry),
                "No preview for this file type",
                &format_bytes(entry.size),
            ),
            QuickLookBody::Error(error) => quick_look_note(
                icons::SHIELD_ALERT,
                theme::ROSE,
                "Couldn't read this file",
                error,
            ),
        };
        div()
            .id("quick-look-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme::SCRIM))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.quick_look = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("quick-look-panel")
                    .w(px(680.))
                    .h(px(520.))
                    .max_h(relative(0.82))
                    .rounded(px(theme::RADIUS_XL))
                    .border_1()
                    .border_color(rgba(theme::BORDER_STRONG))
                    .bg(rgb(theme::POPOVER))
                    .shadow_lg()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                    .child(
                        div()
                            .h(px(52.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_3()
                            .px_4()
                            .border_b_1()
                            .border_color(rgba(theme::BORDER_SOFT))
                            .child(ui::entry_badge(&entry, 30.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_size(px(theme::FONT_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::TEXT))
                                            .truncate()
                                            .child(entry.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(theme::FONT_TINY))
                                            .text_color(rgb(theme::FAINT))
                                            .truncate()
                                            .child(format!(
                                                "{} · {}",
                                                ui::type_label(&entry),
                                                format_bytes(entry.size)
                                            )),
                                    ),
                            )
                            .child(
                                ui::icon_button("quick-look-close", icons::X, false).on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.quick_look = None;
                                        cx.notify();
                                    }),
                                ),
                            ),
                    )
                    .child(div().flex_1().min_h_0().flex().child(body))
                    .child(
                        div()
                            .h(px(30.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_4()
                            .border_t_1()
                            .border_color(rgba(theme::BORDER_SOFT))
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::FAINT))
                            .child(ui::kbd("space"))
                            .child("close")
                            .child(div().flex_1())
                            .child("Quick look"),
                    ),
            )
    }

}

fn quick_look_note(icon: &'static [u8], color: u32, title: &str, hint: &str) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .p_8()
        .child(
            div()
                .size(px(64.))
                .rounded(px(theme::RADIUS_LG))
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba((color << 8) | 0x12))
                .border_1()
                .border_color(rgba((color << 8) | 0x20))
                .child(icons::icon(icon, 30., color)),
        )
        .child(
            div()
                .text_size(px(theme::FONT_UI))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::TEXT_SOFT))
                .child(title.to_string()),
        )
        .child(
            div()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::FAINT))
                .child(hint.to_string()),
        )
        .into_any_element()
}

fn quick_look_body(entry: &EntryInfo) -> QuickLookBody {
    if entry.kind == EntryKind::Directory {
        return QuickLookBody::Folder;
    }
    const LIMIT: u64 = 64 * 1024;
    let truncated = entry.size > LIMIT;
    let bytes = if truncated {
        match std::fs::File::open(&entry.path) {
            Ok(file) => {
                use std::io::Read;
                let mut buffer = Vec::new();
                match file.take(LIMIT).read_to_end(&mut buffer) {
                    Ok(_) => buffer,
                    Err(error) => return QuickLookBody::Error(error.to_string()),
                }
            }
            Err(error) => return QuickLookBody::Error(error.to_string()),
        }
    } else {
        match std::fs::read(&entry.path) {
            Ok(bytes) => bytes,
            Err(error) => return QuickLookBody::Error(error.to_string()),
        }
    };
    if bytes.iter().take(8192).any(|byte| *byte == 0) {
        return QuickLookBody::Binary;
    }
    match String::from_utf8(bytes) {
        Ok(mut text) => {
            if truncated {
                text.push_str("\n\n… preview truncated …");
            }
            QuickLookBody::Text(text)
        }
        Err(_) => QuickLookBody::Binary,
    }
}
