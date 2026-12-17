//! Space-bar quick look: text, Markdown and image previews plus a metadata strip.

use dfe_core::{EntryInfo, EntryKind};
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, ObjectFit, ParentElement, Stateful, Styled,
    div, img, prelude::*, px, relative, rgb, rgba,
};

use crate::app::{ExplorerApp, QuickLook, QuickLookBody};
use crate::icons;
use crate::state::{format_bytes, format_date};
use crate::{theme, ui};

const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "avif", "bmp", "ico"];
const MARKDOWN_EXTENSIONS: &[&str] = &["md", "markdown", "mdown", "mkd"];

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
            QuickLookBody::Text(text) => scroll_body(
                div()
                    .id("quick-look-text")
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::FONT_META))
                    .line_height(relative(1.55))
                    .text_color(rgb(theme::TEXT_SOFT))
                    .whitespace_normal()
                    .child(text.clone())
                    .into_any_element(),
            ),
            QuickLookBody::Markdown(text) => markdown_preview(text),
            QuickLookBody::Image => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .child(
                    img(entry.path.clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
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
                            .h(px(34.))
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
                            .child(div().w(px(10.)))
                            .child(format_date(entry.modified_ms))
                            .child(div().flex_1())
                            .child("Quick look"),
                    )
                    .child(
                        div()
                            .h(px(26.))
                            .flex_none()
                            .px_4()
                            .flex()
                            .items_center()
                            .border_t_1()
                            .border_color(rgba(theme::BORDER_SOFT))
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::FAINT))
                            .truncate()
                            .child(entry.path.clone()),
                    ),
            )
    }
}

fn scroll_body(body: AnyElement) -> AnyElement {
    div()
        .id("quick-look-scroll")
        .size_full()
        .overflow_y_scroll()
        .scrollbar_width(px(8.))
        .p_4()
        .child(body)
        .into_any_element()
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
    let extension = entry.extension.as_deref().unwrap_or_default();
    if IMAGE_EXTENSIONS.contains(&extension) {
        return QuickLookBody::Image;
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
            if MARKDOWN_EXTENSIONS.contains(&extension) {
                QuickLookBody::Markdown(text)
            } else {
                QuickLookBody::Text(text)
            }
        }
        Err(_) => QuickLookBody::Binary,
    }
}

// --- Markdown preview -------------------------------------------------------

#[derive(Debug, PartialEq)]
enum MdBlock {
    Heading(u8, String),
    Paragraph(String),
    Code(String),
    Quote(String),
    Bullet(String),
    Ordered(String, String),
    Rule,
}

fn markdown_preview(text: &str) -> AnyElement {
    let blocks = parse_markdown(text);
    if blocks.is_empty() {
        return scroll_body(
            div()
                .text_size(px(theme::FONT_META))
                .text_color(rgb(theme::FAINT))
                .child("This Markdown file is empty.")
                .into_any_element(),
        );
    }
    let mut column = div()
        .id("quick-look-markdown")
        .flex()
        .flex_col()
        .gap_2()
        .text_color(rgb(theme::TEXT_SOFT))
        .text_size(px(theme::FONT_BODY))
        .line_height(relative(1.5));
    for block in blocks {
        column = column.child(markdown_block(block));
    }
    scroll_body(column.into_any_element())
}

fn markdown_block(block: MdBlock) -> AnyElement {
    match block {
        MdBlock::Heading(level, text) => {
            let size = match level {
                1 => theme::FONT_HEADLINE + 4.,
                2 => theme::FONT_HEADLINE,
                3 => theme::FONT_TITLE,
                _ => theme::FONT_BODY,
            };
            div()
                .when(level <= 2, |heading| heading.mt_2())
                .font_family(theme::DISPLAY_FONT)
                .text_size(px(size))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::TEXT))
                .child(text)
                .into_any_element()
        }
        MdBlock::Paragraph(text) => div().child(text).into_any_element(),
        MdBlock::Code(code) => div()
            .p_3()
            .rounded(px(theme::RADIUS_MD))
            .bg(rgba(theme::BORDER_SOFT))
            .border_1()
            .border_color(rgba(theme::BORDER))
            .font_family(theme::MONO_FONT)
            .text_size(px(theme::FONT_META))
            .text_color(rgb(theme::TEXT))
            .whitespace_normal()
            .child(code)
            .into_any_element(),
        MdBlock::Quote(text) => div()
            .pl_3()
            .border_l_2()
            .border_color(rgba(theme::BORDER_STRONG))
            .text_color(rgb(theme::MUTED))
            .child(text)
            .into_any_element(),
        MdBlock::Bullet(text) => div()
            .flex()
            .gap_2()
            .child(div().flex_none().text_color(rgb(theme::FAINT)).child("•"))
            .child(div().flex_1().min_w_0().whitespace_normal().child(text))
            .into_any_element(),
        MdBlock::Ordered(index, text) => div()
            .flex()
            .gap_2()
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(theme::FAINT))
                    .child(index),
            )
            .child(div().flex_1().min_w_0().whitespace_normal().child(text))
            .into_any_element(),
        MdBlock::Rule => div()
            .h(px(1.))
            .w_full()
            .my_1()
            .bg(rgba(theme::BORDER))
            .into_any_element(),
    }
}

fn parse_markdown(text: &str) -> Vec<MdBlock> {
    let mut blocks = Vec::new();
    let mut paragraph: Vec<String> = Vec::new();
    let mut code: Vec<String> = Vec::new();
    let mut in_code = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            if in_code {
                blocks.push(MdBlock::Code(code.join("\n")));
                code.clear();
                in_code = false;
            } else {
                flush_paragraph(&mut paragraph, &mut blocks);
                in_code = true;
            }
            continue;
        }
        if in_code {
            code.push(line.to_string());
            continue;
        }
        if trimmed.trim().is_empty() {
            flush_paragraph(&mut paragraph, &mut blocks);
            continue;
        }
        let heading = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&heading)
            && trimmed
                .chars()
                .nth(heading)
                .is_some_and(|c| c == ' ' || c == '\t')
        {
            flush_paragraph(&mut paragraph, &mut blocks);
            let title = trimmed[heading..].trim().trim_end_matches('#').trim();
            blocks.push(MdBlock::Heading(heading as u8, strip_inline(title)));
            continue;
        }
        if trimmed.starts_with("---") || trimmed.starts_with("***") || trimmed.starts_with("___") {
            if trimmed.chars().all(|c| c == '-' || c == '*' || c == '_') {
                flush_paragraph(&mut paragraph, &mut blocks);
                blocks.push(MdBlock::Rule);
                continue;
            }
        }
        if let Some(rest) = trimmed.strip_prefix("> ") {
            flush_paragraph(&mut paragraph, &mut blocks);
            blocks.push(MdBlock::Quote(strip_inline(rest)));
            continue;
        }
        if trimmed == ">" {
            flush_paragraph(&mut paragraph, &mut blocks);
            blocks.push(MdBlock::Quote(String::new()));
            continue;
        }
        if let Some(rest) = strip_bullet(trimmed) {
            flush_paragraph(&mut paragraph, &mut blocks);
            blocks.push(MdBlock::Bullet(strip_inline(rest)));
            continue;
        }
        if let Some((index, rest)) = strip_ordered(trimmed) {
            flush_paragraph(&mut paragraph, &mut blocks);
            blocks.push(MdBlock::Ordered(index, strip_inline(rest)));
            continue;
        }
        paragraph.push(strip_inline(trimmed));
    }
    if in_code {
        blocks.push(MdBlock::Code(code.join("\n")));
    }
    flush_paragraph(&mut paragraph, &mut blocks);
    blocks
}

fn flush_paragraph(paragraph: &mut Vec<String>, blocks: &mut Vec<MdBlock>) {
    if !paragraph.is_empty() {
        blocks.push(MdBlock::Paragraph(paragraph.join(" ")));
        paragraph.clear();
    }
}

fn strip_bullet(line: &str) -> Option<&str> {
    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(marker) {
            return Some(rest.trim_start());
        }
    }
    None
}

fn strip_ordered(line: &str) -> Option<(String, &str)> {
    let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    let rest = line[digits..].strip_prefix(". ")?.trim_start();
    Some((format!("{}.", &line[..digits]), rest))
}

/// Drop the most common inline markers so the preview reads cleanly; the
/// rest of the source stays as written.
fn strip_inline(line: &str) -> String {
    let mut out = line.replace("**", "").replace("__", "").replace('`', "");
    while let Some(start) = out.find("![") {
        let Some(end) = out[start..].find("](").map(|i| i + start) else {
            break;
        };
        let Some(close) = out[end..].find(')').map(|i| i + end) else {
            break;
        };
        out.replace_range(start..=close, "");
    }
    while let Some(start) = out.find('[') {
        let Some(mid) = out[start..].find("](").map(|i| i + start) else {
            break;
        };
        let Some(close) = out[mid..].find(')').map(|i| i + mid) else {
            break;
        };
        let label = out[start + 1..mid].to_string();
        let url = out[mid + 2..close].to_string();
        out.replace_range(start..=close, &format!("{label} ({url})"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_parses_headings_lists_and_code() {
        let blocks = parse_markdown(
            "# Title\n\nSome **bold** text.\n\n- one\n- two\n1. first\n> quote\n\n```\nlet x = 1;\n```\n---\n",
        );
        assert_eq!(
            blocks,
            vec![
                MdBlock::Heading(1, "Title".into()),
                MdBlock::Paragraph("Some bold text.".into()),
                MdBlock::Bullet("one".into()),
                MdBlock::Bullet("two".into()),
                MdBlock::Ordered("1.".into(), "first".into()),
                MdBlock::Quote("quote".into()),
                MdBlock::Code("let x = 1;".into()),
                MdBlock::Rule,
            ]
        );
    }

    #[test]
    fn markdown_keeps_underscores_and_turns_links_into_text() {
        assert_eq!(strip_inline("snake_case_name"), "snake_case_name");
        assert_eq!(
            strip_inline("see [docs](https://example.com)"),
            "see docs (https://example.com)"
        );
        assert_eq!(strip_inline("![alt](pic.png) done"), " done");
    }

    #[test]
    fn markdown_handles_unclosed_code_fence() {
        let blocks = parse_markdown("intro\n```\nunclosed");
        assert_eq!(
            blocks,
            vec![
                MdBlock::Paragraph("intro".into()),
                MdBlock::Code("unclosed".into()),
            ]
        );
    }
}
