//! Extended preview bodies shared by quick look and the side preview pane:
//! CSV/TSV tables, e-mail headers and body, hex dumps, archive contents and
//! Word document text.

use std::sync::Arc;

use dfe_vfs::{ArchiveEntryInfo, CsvTable, EmailPreview};
use gpui::{
    AnyElement, FontWeight, IntoElement, ParentElement, Styled, TextAlign, div, prelude::*, px,
    rgb, rgba, uniform_list,
};

use crate::icons;
use crate::state::format_bytes;
use crate::theme;

pub(crate) fn csv_body(table: &CsvTable, id_base: &'static str) -> AnyElement {
    if table.headers.is_empty() && table.rows.is_empty() {
        return note("This table is empty.");
    }
    let columns = table.columns.max(1);
    let mut widths: Vec<f32> = vec![72.; columns];
    for (index, header) in table.headers.iter().enumerate() {
        widths[index] = widths[index].max((header.chars().count() as f32 * 7.5 + 20.).min(240.));
    }
    for row in table.rows.iter().take(200) {
        for (index, field) in row.iter().enumerate() {
            if index < widths.len() {
                widths[index] =
                    widths[index].max((field.chars().count() as f32 * 7.5 + 20.).min(240.));
            }
        }
    }
    let total_width: f32 = widths.iter().sum::<f32>() + 16.;
    let row_cells = |cells: &[String], header: bool| {
        let mut row = div()
            .flex()
            .flex_none()
            .h(px(26.))
            .items_center()
            .border_b_1()
            .border_color(rgba(theme::border_soft()))
            .when(header, |row| row.bg(rgba(theme::border_soft())))
            .text_size(px(theme::FONT_META))
            .when(header, |row| row.font_weight(FontWeight::SEMIBOLD))
            .text_color(rgb(if header {
                theme::text()
            } else {
                theme::text_soft()
            }));
        for index in 0..columns {
            let value = cells.get(index).cloned().unwrap_or_default();
            row = row.child(
                div()
                    .w(px(widths[index]))
                    .flex_none()
                    .px_2()
                    .truncate()
                    .child(value),
            );
        }
        row
    };
    let mut column = div().w(px(total_width)).flex().flex_col();
    column = column.child(row_cells(&table.headers, true));
    const SHOWN_ROWS: usize = 300;
    for row in table.rows.iter().take(SHOWN_ROWS) {
        column = column.child(row_cells(row, false));
    }
    let hidden = table.rows.len().saturating_sub(SHOWN_ROWS) + table.more;
    if hidden > 0 {
        column = column.child(
            div()
                .px_3()
                .py_2()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::faint()))
                .child(format!("… {hidden} more row(s)")),
        );
    }
    div()
        .id(gpui::ElementId::Name(format!("{id_base}-csv").into()))
        .size_full()
        .overflow_scroll()
        .scrollbar_width(px(8.))
        .child(column)
        .into_any_element()
}

pub(crate) fn email_body(mail: &EmailPreview, id_base: &'static str) -> AnyElement {
    let rtl = dfe_vfs::has_rtl(&mail.body) || dfe_vfs::has_rtl(&mail.subject);
    let field = |label: &'static str, value: &str| {
        if value.trim().is_empty() {
            return div().into_any_element();
        }
        div()
            .flex()
            .gap_3()
            .items_start()
            .text_size(px(theme::FONT_META))
            .child(
                div()
                    .w(px(64.))
                    .flex_none()
                    .text_color(rgb(theme::faint()))
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(rgb(theme::text_soft()))
                    .whitespace_normal()
                    .child(value.to_string()),
            )
            .into_any_element()
    };
    let mut column = div()
        .flex()
        .flex_col()
        .gap_2()
        .p_4()
        .when(rtl, |column| column.rtl().text_align(TextAlign::Right));
    column = column
        .child(
            div()
                .text_size(px(theme::FONT_TITLE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::text()))
                .whitespace_normal()
                .child(if mail.subject.trim().is_empty() {
                    "(no subject)".to_string()
                } else {
                    mail.subject.clone()
                }),
        )
        .child(field("From", &mail.from))
        .child(field("To", &mail.to))
        .child(field("Date", &mail.date));
    if !mail.attachments.is_empty() {
        let mut attachments = div().flex().flex_wrap().gap_2().pt_1();
        for (name, size) in &mail.attachments {
            attachments = attachments.child(
                div()
                    .px_2()
                    .py_1()
                    .rounded(px(theme::RADIUS_SM))
                    .border_1()
                    .border_color(rgba(theme::border()))
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::muted()))
                    .child(format!("{} · {}", name, format_bytes(*size as u64))),
            );
        }
        column = column.child(attachments);
    }
    if !mail.body.trim().is_empty() {
        column = column
            .child(div().h(px(1.)).bg(rgba(theme::border_soft())))
            .child(
                div()
                    .text_size(px(theme::FONT_BODY))
                    .line_height(gpui::relative(1.5))
                    .text_color(rgb(theme::text_soft()))
                    .whitespace_normal()
                    .child(mail.body.clone()),
            );
    }
    div()
        .id(gpui::ElementId::Name(format!("{id_base}-mail").into()))
        .size_full()
        .overflow_y_scroll()
        .scrollbar_width(px(8.))
        .child(column)
        .into_any_element()
}

pub(crate) fn hex_body(bytes: Arc<Vec<u8>>, total: u64, id_base: &'static str) -> AnyElement {
    if bytes.is_empty() {
        return note("This file is empty.");
    }
    let rows =
        (bytes.len() + dfe_vfs::preview_extra::HEX_ROW - 1) / dfe_vfs::preview_extra::HEX_ROW;
    let data = bytes.clone();
    let list = uniform_list(
        format!("{id_base}-hex"),
        rows,
        move |range, _window, _cx| {
            range
                .map(|row| {
                    let (offset, hex, ascii) = dfe_vfs::hex_row(&data, row);
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .h(px(18.))
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::FONT_TINY))
                        .whitespace_nowrap()
                        .child(
                            div()
                                .flex_none()
                                .text_color(rgb(theme::faint()))
                                .child(offset),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_color(rgb(theme::text_soft()))
                                .child(hex),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_color(rgb(theme::accent_soft()))
                                .child(ascii),
                        )
                        .into_any_element()
                })
                .collect::<Vec<_>>()
        },
    );
    let mut body = div().size_full().flex().flex_col();
    if (bytes.len() as u64) < total {
        body = body.child(
            div()
                .flex_none()
                .px_4()
                .py_1()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::faint()))
                .child(format!(
                    "First {} of {}",
                    format_bytes(bytes.len() as u64),
                    format_bytes(total)
                )),
        );
    }
    body.child(div().flex_1().min_h_0().px_4().py_2().child(list))
        .into_any_element()
}

pub(crate) fn archive_body(entries: &[ArchiveEntryInfo], id_base: &'static str) -> AnyElement {
    let folders = entries.iter().filter(|entry| entry.is_dir).count();
    let files = entries.len().saturating_sub(folders);
    let bytes: u64 = entries.iter().map(|entry| entry.size).sum();
    let rows = entries.to_vec();
    let list = uniform_list(
        format!("{id_base}-archive"),
        rows.len(),
        move |range, _window, _cx| {
            range
                .map(|row| {
                    let entry = &rows[row];
                    let depth = entry.name.matches('/').count();
                    let name = entry.name.rsplit('/').next().unwrap_or(&entry.name);
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .h(px(24.))
                        .pl(px(8. + depth as f32 * 14.))
                        .pr(px(8.))
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(if entry.is_dir {
                            theme::text()
                        } else {
                            theme::text_soft()
                        }))
                        .child(icons::icon(
                            if entry.is_dir {
                                icons::FOLDER
                            } else {
                                icons::FILE
                            },
                            13.,
                            if entry.is_dir {
                                theme::amber()
                            } else {
                                theme::faint()
                            },
                        ))
                        .child(div().flex_1().min_w_0().truncate().child(name.to_string()))
                        .when(!entry.is_dir, |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .text_size(px(theme::FONT_TINY))
                                    .text_color(rgb(theme::faint()))
                                    .child(format_bytes(entry.size)),
                            )
                        })
                        .into_any_element()
                })
                .collect::<Vec<_>>()
        },
    );
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .flex_none()
                .px_4()
                .py_2()
                .border_b_1()
                .border_color(rgba(theme::border_soft()))
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::muted()))
                .child(format!(
                    "{folders} folder(s) · {files} file(s) · {}",
                    format_bytes(bytes)
                )),
        )
        .child(div().flex_1().min_h_0().py_1().child(list))
        .into_any_element()
}

pub(crate) fn document_body(text: &str, id_base: &'static str) -> AnyElement {
    if text.trim().is_empty() {
        return note("This document has no text.");
    }
    let rtl = dfe_vfs::has_rtl(text);
    let body = div()
        .flex()
        .flex_col()
        .gap_2()
        .p_4()
        .text_size(px(theme::FONT_BODY))
        .line_height(gpui::relative(1.55))
        .text_color(rgb(theme::text_soft()))
        .when(rtl, |body| body.rtl().text_align(TextAlign::Right));
    let mut column = body;
    for paragraph in text.split('\n') {
        if paragraph.trim().is_empty() {
            column = column.child(div().h(px(6.)));
        } else {
            column = column.child(div().whitespace_normal().child(paragraph.to_string()));
        }
    }
    div()
        .id(gpui::ElementId::Name(format!("{id_base}-doc").into()))
        .size_full()
        .overflow_y_scroll()
        .scrollbar_width(px(8.))
        .child(column)
        .into_any_element()
}

fn note(message: &str) -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .p_6()
        .text_size(px(theme::FONT_META))
        .text_color(rgb(theme::faint()))
        .child(message.to_string())
        .into_any_element()
}
