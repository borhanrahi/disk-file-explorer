use std::sync::Arc;

use dfe_core::{EntryInfo, EntryKind};
use gpui::{
    AnyView, App, AppContext, Context, Div, ElementId, FontFeatures, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, rgb, rgba,
};

use crate::icons;
use crate::state::ViewMode;
use crate::theme;

/// A small hover card that names an icon-only control and its shortcut.
pub struct Tooltip {
    text: SharedString,
}

impl Render for Tooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(6.))
            .rounded(px(theme::RADIUS_SM))
            .border_1()
            .border_color(rgba(theme::border_strong()))
            .bg(rgb(theme::popover()))
            .text_color(rgb(theme::text()))
            .text_size(px(theme::FONT_TINY))
            .font_weight(FontWeight::MEDIUM)
            .max_w(px(280.))
            .whitespace_normal()
            .child(self.text.clone())
    }
}

/// Build the tooltip closure for `.tooltip(ui::tooltip(..))`.
pub fn tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_window, cx| {
        let text = text.clone();
        cx.new(|_| Tooltip { text }).into()
    }
}

pub fn tnum() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_string(), 1)]))
}

/// The colour tags a file can carry, in menu order.
pub const TAG_COLOURS: [&str; 7] = ["red", "orange", "yellow", "green", "blue", "purple", "grey"];

pub fn tag_color(name: &str) -> u32 {
    match name {
        "red" => theme::rose(),
        "orange" => theme::orange(),
        "yellow" => theme::yellow(),
        "green" => theme::emerald(),
        "blue" => theme::accent(),
        "purple" => theme::violet(),
        _ => theme::slate(),
    }
}

pub fn tag_label(name: &str) -> &'static str {
    match name {
        "red" => "Red",
        "orange" => "Orange",
        "yellow" => "Yellow",
        "green" => "Green",
        "blue" => "Blue",
        "purple" => "Purple",
        _ => "Grey",
    }
}

pub fn view_icon(view: ViewMode) -> &'static [u8] {
    match view {
        ViewMode::Details => icons::LIST,
        ViewMode::List => icons::LIST,
        ViewMode::Grid => icons::LAYOUT_GRID,
        ViewMode::Columns => icons::PANEL_RIGHT,
        ViewMode::Photos => icons::IMAGE,
    }
}

pub fn location_icon(id: &str) -> &'static [u8] {
    match id {
        "home" => icons::HOUSE,
        "desktop" => icons::MONITOR,
        "downloads" => icons::DOWNLOAD,
        "documents" => icons::FILE_TEXT,
        "pictures" => icons::IMAGE,
        "music" => icons::MUSIC,
        "videos" => icons::CLAPPERBOARD,
        "recycle" => icons::TRASH_2,
        _ => icons::FOLDER,
    }
}

pub fn entry_color(entry: &EntryInfo) -> u32 {
    if entry.kind == EntryKind::Directory {
        return theme::amber();
    }
    match entry.extension.as_deref() {
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "svg" | "bmp" | "ico") => {
            theme::pink()
        }
        Some("mp4" | "mkv" | "mov" | "webm" | "avi" | "wmv") => theme::violet(),
        Some("mp3" | "flac" | "wav" | "ogg" | "opus" | "m4a" | "aac") => theme::cyan(),
        Some("zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "zst" | "iso") => theme::orange(),
        Some("rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go" | "c" | "cpp" | "h" | "java") => {
            theme::emerald()
        }
        Some("json" | "toml" | "yaml" | "yml") => theme::yellow(),
        Some("md") => theme::accent_soft(),
        Some("txt" | "log") => theme::slate(),
        Some("pdf") => theme::rose(),
        Some("exe" | "msi" | "dll" | "bat" | "ps1") => theme::slate(),
        Some("csv" | "db" | "sqlite" | "sql") => theme::emerald(),
        Some("ttf" | "otf" | "woff" | "woff2") => theme::violet(),
        _ => theme::slate(),
    }
}

pub fn entry_icon(entry: &EntryInfo) -> &'static [u8] {
    if entry.kind == EntryKind::Directory {
        return icons::FOLDER;
    }
    match entry.extension.as_deref() {
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "svg" | "bmp" | "ico") => {
            icons::IMAGE
        }
        Some("mp4" | "mkv" | "mov" | "webm" | "avi" | "wmv") => icons::VIDEO,
        Some("mp3" | "flac" | "wav" | "ogg" | "opus" | "m4a" | "aac") => icons::MUSIC,
        Some("zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "zst") => icons::ARCHIVE,
        Some("rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go" | "c" | "cpp" | "h" | "java") => {
            icons::CODE_XML
        }
        Some("json") => icons::FILE_JSON,
        Some("toml" | "yaml" | "yml") => icons::BRACES,
        Some("md") => icons::BOOK_OPEN,
        Some("txt" | "log") => icons::FILE_TEXT,
        Some("pdf") => icons::FILE_TEXT,
        Some("exe" | "msi" | "dll") => icons::APP_WINDOW,
        Some("bat" | "ps1" | "sh") => icons::TERMINAL,
        Some("csv" | "db" | "sqlite" | "sql") => icons::DATABASE,
        Some("ttf" | "otf" | "woff" | "woff2") => icons::TYPE,
        Some("iso") => icons::DISC_3,
        Some("msix" | "appx" | "deb" | "rpm") => icons::PACKAGE,
        _ => icons::FILE,
    }
}

pub fn entry_badge(entry: &EntryInfo, size: f32) -> Div {
    let color = entry_color(entry);
    div()
        .size(px(size))
        .flex_none()
        .rounded(px(size * 0.3))
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba((color << 8) | 0x12))
        .border_1()
        .border_color(rgba((color << 8) | 0x20))
        .child(icons::icon(entry_icon(entry), size * 0.56, color))
}

pub fn type_label(entry: &EntryInfo) -> String {
    if entry.kind == EntryKind::Directory {
        return "Folder".to_string();
    }
    match &entry.extension {
        Some(ext) => format!("{} file", ext.to_uppercase()),
        None => "File".to_string(),
    }
}

pub fn icon_button(id: impl Into<ElementId>, data: &'static [u8], active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(28.))
        .rounded(px(theme::RADIUS_SM))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .when(active, |button| button.bg(rgb(theme::accent())))
        .when(!active, |button| {
            button.hover(|style| style.bg(rgba(theme::hover())))
        })
        .active(|style| style.opacity(0.7))
        .child(icons::icon(
            data,
            16.,
            if active {
                theme::on_accent()
            } else {
                theme::muted()
            },
        ))
}

pub fn nav_button(
    id: impl Into<ElementId>,
    data: &'static [u8],
    enabled: bool,
    compact: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(if compact { 26. } else { 32. }))
        .rounded_full()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .when(enabled, |button| {
            button
                .cursor_pointer()
                .hover(|style| style.bg(rgba(theme::hover_strong())))
                .active(|style| style.opacity(0.7))
        })
        .child(icons::icon(
            data,
            if compact { 15. } else { 17. },
            if enabled {
                theme::text_soft()
            } else {
                theme::faint()
            },
        ))
}

pub fn divider() -> Div {
    div().h(px(16.)).w(px(1.)).bg(rgba(theme::border())).mx_1()
}

pub fn kbd(label: impl Into<SharedString>) -> Div {
    div()
        .h(px(18.))
        .min_w(px(18.))
        .px_1()
        .rounded(px(theme::RADIUS_XS))
        .border_1()
        .border_color(rgba(theme::border()))
        .bg(rgba(theme::border_soft()))
        .flex()
        .items_center()
        .justify_center()
        .font_family(theme::MONO_FONT)
        .font_features(tnum())
        .text_size(px(theme::FONT_TINY))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme::dim()))
        .child(label.into())
}

pub fn section_label(label: &'static str) -> Div {
    div()
        .px_2()
        .pt_3()
        .pb_1()
        .text_size(px(theme::FONT_LABEL))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme::faint()))
        .child(label)
}

pub fn meta_row(label: &'static str, value: impl Into<SharedString>) -> Div {
    meta_row_inner(label, value, false)
}

/// A metadata row whose value is a path or other monospaced string.
pub fn meta_row_mono(label: &'static str, value: impl Into<SharedString>) -> Div {
    meta_row_inner(label, value, true)
}

fn meta_row_inner(label: &'static str, value: impl Into<SharedString>, mono: bool) -> Div {
    div()
        .flex()
        .items_start()
        .justify_between()
        .gap_3()
        .py_1p5()
        .border_b_1()
        .border_color(rgba(theme::border_soft()))
        .child(
            div()
                .flex_none()
                .w(px(68.))
                .text_size(px(theme::FONT_META))
                .text_color(rgb(theme::dim()))
                .child(label),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(px(theme::FONT_META))
                .text_color(rgb(theme::text_soft()))
                .text_right()
                .truncate()
                .when(mono, |value| value.font_family(theme::MONO_FONT))
                .child(value.into()),
        )
}

pub fn pill_button(
    id: impl Into<ElementId>,
    label: &'static str,
    data: &'static [u8],
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(28.))
        .px_2()
        .rounded(px(theme::RADIUS_SM))
        .border_1()
        .border_color(rgba(theme::border()))
        .bg(rgb(theme::raised()))
        .flex()
        .items_center()
        .gap_1()
        .cursor_pointer()
        .text_size(px(theme::FONT_UI))
        .text_color(rgb(theme::text_soft()))
        .hover(|style| {
            style
                .bg(rgb(theme::raised_hover()))
                .border_color(rgba(theme::border_strong()))
        })
        .active(|style| style.opacity(0.8))
        .child(icons::icon(data, 13., theme::muted()))
        .child(label)
}

pub fn badge(label: impl Into<SharedString>) -> Div {
    div()
        .rounded_full()
        .px_1p5()
        .py_0p5()
        .border_1()
        .border_color(rgba(theme::border()))
        .bg(rgba(theme::border_soft()))
        .font_features(tnum())
        .text_size(px(theme::FONT_TINY))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme::muted()))
        .child(label.into())
}
