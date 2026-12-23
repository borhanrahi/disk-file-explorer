//! Space-bar quick look: images, Markdown, text and code, PDF pages, fonts and
//! audio/video covers or first frames, plus a metadata strip.

use std::borrow::Cow;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dfe_core::{EntryInfo, EntryKind};
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, HighlightStyle, ParentElement, RenderImage,
    ScrollDelta, ScrollWheelEvent, Stateful, Styled, StyledText, TextAlign, Window, div, img,
    prelude::*, px, relative, rgb, rgba,
};

use super::preview_extended::{archive_body, csv_body, document_body, email_body, hex_body};
use crate::app::{ExplorerApp, ImageState, QuickLook, QuickLookBody};
use crate::icons;
use crate::state::{format_bytes, format_date};
use crate::{theme, ui};

const PDF_PAGE_WIDTH: u32 = 2048;
const IMAGE_MAX_SIDE: u32 = 4096;
const PANEL_MAX_WIDTH: f32 = 1180.;
const PANEL_MAX_HEIGHT: f32 = 840.;
const PANEL_WIDTH_RATIO: f32 = 0.94;
const PANEL_HEIGHT_RATIO: f32 = 0.94;
const PANEL_HEADER: f32 = 52.;
const PANEL_FOOTER: f32 = 34.;
const PANEL_PATH: f32 = 26.;
const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 8.0;
const ZOOM_STEP: f32 = 1.25;
const FONT_EXTENSIONS: &[&str] = &["ttf", "otf", "ttc", "otc"];
const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "wav", "flac", "aac", "m4a", "ogg", "oga", "opus", "wma", "aif", "aiff", "ac3", "mka",
    "mid", "midi",
];
const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mov", "wmv", "avi", "mkv", "webm", "flv", "mpg", "mpeg", "3gp", "ts", "mts",
    "m2ts", "ogv", "vob", "asf", "rm", "rmvb",
];

const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "avif", "bmp", "ico"];
const TABLE_EXTENSIONS: &[&str] = &["csv", "tsv", "tab", "psv"];
const ARCHIVE_EXTENSIONS: &[&str] = &[
    "zip", "rar", "7z", "tar", "gz", "tgz", "tar.zst", "tzst", "iso",
];
const DOCUMENT_EXTENSIONS: &[&str] = &["docx"];
const HEX_HEAD: usize = 256 * 1024;
const MARKDOWN_EXTENSIONS: &[&str] = &["md", "markdown", "mdown", "mkd"];
const CODE_EXTENSIONS: &[&str] = &[
    "rs",
    "py",
    "pyw",
    "js",
    "jsx",
    "mjs",
    "cjs",
    "ts",
    "tsx",
    "c",
    "h",
    "cc",
    "cpp",
    "cxx",
    "hpp",
    "cs",
    "java",
    "kt",
    "kts",
    "go",
    "rb",
    "php",
    "swift",
    "m",
    "mm",
    "lua",
    "sh",
    "bash",
    "zsh",
    "ps1",
    "bat",
    "cmd",
    "html",
    "htm",
    "css",
    "scss",
    "sass",
    "less",
    "json",
    "jsonc",
    "toml",
    "yaml",
    "yml",
    "xml",
    "sql",
    "ini",
    "cfg",
    "conf",
    "env",
    "svelte",
    "vue",
    "dart",
    "r",
    "pl",
    "hs",
    "ex",
    "exs",
    "zig",
    "nim",
    "gradle",
    "cmake",
    "makefile",
    "dockerfile",
    "asm",
    "s",
    "vb",
    "groovy",
    "tf",
    "proto",
    "graphql",
];

impl ExplorerApp {
    pub(crate) fn open_quick_look(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry().cloned() else {
            return;
        };
        self.quick_look_token = self.quick_look_token.wrapping_add(1);
        let token = self.quick_look_token;
        let (body, job) = quick_look_body(&entry, cx);
        self.quick_look = Some(QuickLook {
            entry,
            body,
            zoom: 1.0,
            token,
        });
        self.quick_look_task = None;
        if let Some(job) = job {
            self.spawn_quick_look_job(job, token, PreviewSlot::Overlay, cx);
        }
        cx.notify();
    }

    pub(crate) fn close_quick_look(&mut self, cx: &mut Context<Self>) {
        self.quick_look = None;
        self.quick_look_task = None;
        cx.notify();
    }

    fn spawn_quick_look_job(
        &mut self,
        job: PreviewJob,
        token: u64,
        slot: PreviewSlot,
        cx: &mut Context<Self>,
    ) {
        let entry_path = match slot {
            PreviewSlot::Overlay => self.quick_look.as_ref(),
            PreviewSlot::Side => self.side_preview.as_ref(),
        }
        .map(|look| look.entry.path.clone());
        let Some(entry_path) = entry_path else {
            return;
        };
        let task = cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_spawn(async move {
                    match job {
                        PreviewJob::Image { path } => {
                            QuickLookLoad::Image(dfe_vfs::decode_image_file(&path, IMAGE_MAX_SIDE))
                        }
                        PreviewJob::Pdf { path, page } => QuickLookLoad::Pdf(
                            page,
                            dfe_vfs::render_pdf_page(&path, page, PDF_PAGE_WIDTH),
                        ),
                        PreviewJob::Media { path, video } => {
                            QuickLookLoad::Media(video, dfe_vfs::shell_thumbnail(&path))
                        }
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                let target = match slot {
                    PreviewSlot::Overlay => {
                        this.quick_look_task = None;
                        this.quick_look.as_mut()
                    }
                    PreviewSlot::Side => {
                        this.side_preview_task = None;
                        this.side_preview.as_mut()
                    }
                };
                if let Some(look) = target {
                    if look.token == token && look.entry.path == entry_path {
                        apply_quick_look_load(look, loaded);
                        cx.notify();
                    }
                }
            })
            .ok();
        });
        match slot {
            PreviewSlot::Overlay => self.quick_look_task = Some(task),
            PreviewSlot::Side => self.side_preview_task = Some(task),
        }
    }

    /// Keep the right-hand preview on the selected entry while the pane is open.
    pub(crate) fn refresh_side_preview(&mut self, cx: &mut Context<Self>) {
        if !self.preview_open {
            self.side_preview = None;
            return;
        }
        let Some(entry) = self.selected_entry().cloned() else {
            self.side_preview = None;
            return;
        };
        if self
            .side_preview
            .as_ref()
            .is_some_and(|look| look.entry.path == entry.path)
        {
            return;
        }
        self.side_preview_token += 1;
        let token = self.side_preview_token;
        let (body, job) = quick_look_body(&entry, cx);
        self.side_preview = Some(QuickLook {
            entry,
            body,
            zoom: 1.0,
            token,
        });
        self.side_preview_task = None;
        if let Some(job) = job {
            self.spawn_quick_look_job(job, token, PreviewSlot::Side, cx);
        }
    }

    /// Turn to another PDF page while quick look is open.
    pub(crate) fn quick_look_turn_page(&mut self, delta: i32, cx: &mut Context<Self>) {
        let Some(look) = self.quick_look.as_ref() else {
            return;
        };
        let QuickLookBody::Pdf { page, pages, .. } = &look.body else {
            return;
        };
        if *pages == 0 {
            return;
        }
        let next = (*page as i32 + delta).clamp(0, *pages as i32 - 1) as u32;
        if next == *page {
            return;
        }
        let path = dfe_vfs::archive::materialize(&look.entry.path)
            .unwrap_or_else(|_| PathBuf::from(&look.entry.path));
        self.quick_look_token = self.quick_look_token.wrapping_add(1);
        let token = self.quick_look_token;
        if let Some(look) = self.quick_look.as_mut() {
            look.token = token;
            if let QuickLookBody::Pdf { page, image, .. } = &mut look.body {
                *page = next;
                *image = ImageState::Loading;
            }
        }
        cx.notify();
        self.spawn_quick_look_job(
            PreviewJob::Pdf { path, page: next },
            token,
            PreviewSlot::Overlay,
            cx,
        );
    }

    /// Zoom an image or PDF page. A factor above 1 zooms in.
    pub(crate) fn quick_look_zoom(&mut self, factor: f32, cx: &mut Context<Self>) {
        let Some(look) = self.quick_look.as_mut() else {
            return;
        };
        if !quick_look_zoomed(&look.body) {
            return;
        }
        look.zoom = (look.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        cx.notify();
    }

    pub(crate) fn quick_look_reset_zoom(&mut self, cx: &mut Context<Self>) {
        let Some(look) = self.quick_look.as_mut() else {
            return;
        };
        if !quick_look_zoomed(&look.body) {
            return;
        }
        look.zoom = 1.0;
        cx.notify();
    }

    pub(crate) fn quick_look_view(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(look) = self.quick_look.clone() else {
            return div().id("quick-look-empty");
        };
        let entry = look.entry.clone();
        let screen = window.bounds().size;
        let panel_w = (f32::from(screen.width) * PANEL_WIDTH_RATIO)
            .min(PANEL_MAX_WIDTH)
            .max(320.);
        let panel_h = (f32::from(screen.height) * PANEL_HEIGHT_RATIO)
            .min(PANEL_MAX_HEIGHT)
            .max(260.);
        let view_w = (panel_w - 2.).max(1.);
        let view_h = (panel_h - PANEL_HEADER - PANEL_FOOTER - PANEL_PATH - 2.).max(1.);
        let zoom = look.zoom;
        let is_pdf = matches!(look.body, QuickLookBody::Pdf { .. });
        let body = preview_body_for(&entry, &look.body, zoom, view_w, view_h, "quick-look-view");
        div()
            .id("quick-look-scrim")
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
                this.close_quick_look(cx);
            }))
            .child(
                div()
                    .id("quick-look-panel")
                    .w(px(panel_w))
                    .h(px(panel_h))
                    .rounded(px(theme::RADIUS_XL))
                    .border_1()
                    .border_color(rgba(theme::border_strong()))
                    .bg(rgb(theme::popover()))
                    .shadow_lg()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                    .when(is_pdf, |panel| {
                        panel.on_scroll_wheel(cx.listener(
                            |this, event: &ScrollWheelEvent, _window, cx| {
                                let delta = match event.delta {
                                    ScrollDelta::Pixels(point) => f32::from(point.y),
                                    ScrollDelta::Lines(point) => point.y,
                                };
                                if delta < -0.01 {
                                    this.quick_look_turn_page(1, cx);
                                } else if delta > 0.01 {
                                    this.quick_look_turn_page(-1, cx);
                                }
                                cx.stop_propagation();
                            },
                        ))
                    })
                    .child(
                        div()
                            .h(px(PANEL_HEADER))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_3()
                            .px_4()
                            .border_b_1()
                            .border_color(rgba(theme::border_soft()))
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
                                            .text_color(rgb(theme::text()))
                                            .truncate()
                                            .child(entry.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(theme::FONT_TINY))
                                            .text_color(rgb(theme::faint()))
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
                                        this.close_quick_look(cx);
                                    }),
                                ),
                            ),
                    )
                    .child(div().flex_1().min_h_0().flex().child(body))
                    .child(
                        div()
                            .h(px(PANEL_FOOTER))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_4()
                            .border_t_1()
                            .border_color(rgba(theme::border_soft()))
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::faint()))
                            .child(ui::kbd("space"))
                            .child("close")
                            .child(div().w(px(10.)))
                            .child(format_date(entry.modified_ms))
                            .when_some(pdf_label(&look.body), |row, label| {
                                row.child(div().w(px(10.)))
                                    .child(label)
                                    .child(" · ← → or wheel pages")
                            })
                            .child(div().flex_1())
                            .when(quick_look_zoomed(&look.body), |row| {
                                row.child(zoom_chip("quick-look-zoom-out", "−").on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.quick_look_zoom(1.0 / ZOOM_STEP, cx);
                                    }),
                                ))
                                .child(
                                    zoom_chip(
                                        "quick-look-zoom-reset",
                                        format!("{:.0}%", zoom * 100.),
                                    )
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _, cx| {
                                            this.quick_look_reset_zoom(cx);
                                        },
                                    )),
                                )
                                .child(
                                    zoom_chip("quick-look-zoom-in", "+").on_click(cx.listener(
                                        |this, _: &ClickEvent, _, cx| {
                                            this.quick_look_zoom(ZOOM_STEP, cx);
                                        },
                                    )),
                                )
                            })
                            .child(div().w(px(10.)))
                            .child("Quick look"),
                    )
                    .child(
                        div()
                            .h(px(PANEL_PATH))
                            .flex_none()
                            .px_4()
                            .flex()
                            .items_center()
                            .border_t_1()
                            .border_color(rgba(theme::border_soft()))
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::faint()))
                            .truncate()
                            .child(entry.path.clone()),
                    ),
            )
    }
}

#[derive(Clone, Copy)]
enum PreviewSlot {
    Overlay,
    Side,
}

enum PreviewJob {
    Image { path: PathBuf },
    Pdf { path: PathBuf, page: u32 },
    Media { path: PathBuf, video: bool },
}

enum QuickLookLoad {
    Image(Result<dfe_vfs::PreviewImage, String>),
    Pdf(u32, Result<dfe_vfs::PdfPage, String>),
    Media(bool, Result<dfe_vfs::PreviewImage, String>),
}

fn image_state(result: Result<dfe_vfs::PreviewImage, String>) -> ImageState {
    match result {
        Ok(image) => match preview_render_image(image) {
            Ok(image) => ImageState::Ready(image),
            Err(error) => ImageState::Failed(error),
        },
        Err(error) => ImageState::Failed(error),
    }
}

fn apply_quick_look_load(look: &mut QuickLook, loaded: QuickLookLoad) {
    match loaded {
        QuickLookLoad::Image(result) => {
            look.body = QuickLookBody::Image(image_state(result));
        }
        QuickLookLoad::Pdf(page, result) => {
            let previous_pages = match &look.body {
                QuickLookBody::Pdf { pages, .. } => *pages,
                _ => 0,
            };
            look.body = match result {
                Ok(rendered) => QuickLookBody::Pdf {
                    image: image_state(Ok(rendered.image)),
                    page: rendered.page,
                    pages: rendered.pages,
                },
                Err(error) => QuickLookBody::Pdf {
                    image: ImageState::Failed(error),
                    page,
                    pages: previous_pages,
                },
            };
        }
        QuickLookLoad::Media(video, result) => {
            let state = match result {
                Ok(image) => match preview_render_image(image) {
                    Ok(image) => ImageState::Ready(image),
                    Err(_) => ImageState::Empty,
                },
                Err(_) => ImageState::Empty,
            };
            look.body = if video {
                QuickLookBody::Video(state)
            } else {
                QuickLookBody::Audio(state)
            };
        }
    }
}

fn quick_look_zoomed(body: &QuickLookBody) -> bool {
    matches!(
        body,
        QuickLookBody::Image(ImageState::Ready(_))
            | QuickLookBody::Pdf {
                image: ImageState::Ready(_),
                ..
            }
            | QuickLookBody::Audio(ImageState::Ready(_))
            | QuickLookBody::Video(ImageState::Ready(_))
    )
}

fn zoom_chip(id: &'static str, label: impl Into<String>) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(22.))
        .min_w(px(26.))
        .px_2()
        .rounded(px(theme::RADIUS_SM))
        .border_1()
        .border_color(rgba(theme::border()))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_size(px(theme::FONT_TINY))
        .text_color(rgb(theme::text_soft()))
        .hover(|style| style.bg(rgba(theme::hover_strong())))
        .child(label.into())
}

fn pdf_label(body: &QuickLookBody) -> Option<String> {
    match body {
        QuickLookBody::Pdf { page, pages, .. } if *pages > 0 => {
            Some(format!("Page {} of {}", page + 1, pages))
        }
        _ => None,
    }
}

pub(crate) fn preview_render_image(
    image: dfe_vfs::PreviewImage,
) -> Result<Arc<RenderImage>, String> {
    let buffer = image::RgbaImage::from_raw(image.width, image.height, image.rgba)
        .ok_or_else(|| "Preview image is damaged".to_string())?;
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

/// The preview body shared by the quick look overlay and the side preview
/// pane: the same renderers, with scroll ids that keep both lists apart.
pub(crate) fn preview_body_for(
    entry: &EntryInfo,
    body: &QuickLookBody,
    zoom: f32,
    view_w: f32,
    view_h: f32,
    id_base: &'static str,
) -> AnyElement {
    match body {
        QuickLookBody::Text(text) => {
            let is_code = entry
                .extension
                .as_deref()
                .is_some_and(|extension| CODE_EXTENSIONS.contains(&extension));
            quick_look_text_body(text, is_code, id_base)
        }
        QuickLookBody::Markdown(text) => markdown_preview(text, id_base),
        QuickLookBody::Csv(table) => csv_body(table, id_base),
        QuickLookBody::Email(mail) => email_body(mail, id_base),
        QuickLookBody::Hex { bytes, total } => hex_body(bytes.clone(), *total, id_base),
        QuickLookBody::Archive(entries) => archive_body(entries, id_base),
        QuickLookBody::Document(text) => document_body(text, id_base),
        QuickLookBody::Image(state) => image_state_body(state, zoom, view_w, view_h, id_base),
        QuickLookBody::Pdf { image, .. } => image_state_body(image, zoom, view_w, view_h, id_base),
        QuickLookBody::Font {
            family,
            style,
            glyphs,
        } => font_preview(family, style, *glyphs, id_base),
        QuickLookBody::Audio(state) => match state {
            ImageState::Empty => quick_look_note(
                icons::MUSIC,
                theme::violet(),
                "Audio file",
                "No cover art in this file.",
            ),
            _ => image_state_body(state, zoom, view_w, view_h, id_base),
        },
        QuickLookBody::Video(state) => match state {
            ImageState::Empty => quick_look_note(
                icons::VIDEO,
                theme::cyan(),
                "Video file",
                "No frame preview available.",
            ),
            _ => image_state_body(state, zoom, view_w, view_h, id_base),
        },
        QuickLookBody::Folder => quick_look_note(
            icons::FOLDER_OPEN,
            theme::amber(),
            "Folder",
            "Open it to browse its contents.",
        ),
        QuickLookBody::Binary => quick_look_note(
            ui::entry_icon(entry),
            ui::entry_color(entry),
            "No preview for this file type",
            &format_bytes(entry.size),
        ),
        QuickLookBody::Error(error) => quick_look_note(
            icons::SHIELD_ALERT,
            theme::rose(),
            "Couldn't read this file",
            error,
        ),
    }
}

fn image_state_body(
    state: &ImageState,
    zoom: f32,
    view_w: f32,
    view_h: f32,
    id_base: &'static str,
) -> AnyElement {
    match state {
        ImageState::Loading => quick_look_note(
            icons::EYE,
            theme::accent(),
            "Loading preview…",
            "Please wait a moment.",
        ),
        ImageState::Ready(image) => quick_look_image(image.clone(), zoom, view_w, view_h, id_base),
        ImageState::Empty => quick_look_note(
            icons::IMAGE,
            theme::muted(),
            "No preview",
            "This file has no picture to show.",
        ),
        ImageState::Failed(error) => quick_look_note(
            icons::SHIELD_ALERT,
            theme::rose(),
            "Couldn't read this file",
            error,
        ),
    }
}

fn quick_look_image(
    image: Arc<RenderImage>,
    zoom: f32,
    view_w: f32,
    view_h: f32,
    id_base: &'static str,
) -> AnyElement {
    let size = image.size(0);
    let width = size.width.0.max(1) as f32;
    let height = size.height.0.max(1) as f32;
    let fit = (view_w / width).min(view_h / height);
    let display_w = (width * fit * zoom).max(1.);
    let display_h = (height * fit * zoom).max(1.);
    div()
        .id(gpui::ElementId::Name(format!("{id_base}-image").into()))
        .size_full()
        .overflow_scroll()
        .scrollbar_width(px(8.))
        .child(
            div()
                .min_w_full()
                .min_h_full()
                .flex()
                .items_center()
                .justify_center()
                .child(img(image).w(px(display_w)).h(px(display_h))),
        )
        .into_any_element()
}

fn scroll_body(body: AnyElement, id_base: &'static str) -> AnyElement {
    div()
        .id(id_base)
        .size_full()
        .overflow_y_scroll()
        .scrollbar_width(px(8.))
        .p_4()
        .child(body)
        .into_any_element()
}

/// Monospace body shared by text and code previews. Code gets a syntax colour
/// pass; plain text stays as written.
fn quick_look_text_body(text: &str, is_code: bool, id_base: &'static str) -> AnyElement {
    let mut body = div()
        .font_family(theme::MONO_FONT)
        .text_size(px(theme::FONT_META))
        .line_height(relative(1.55))
        .text_color(rgb(theme::text_soft()))
        .whitespace_normal()
        .when(dfe_vfs::has_rtl(text), |body| {
            body.rtl().text_align(TextAlign::Right)
        });
    body = if is_code {
        body.child(StyledText::new(text.to_string()).with_highlights(highlight_code(text)))
    } else {
        body.child(text.to_string())
    };
    scroll_body(body.into_any_element(), id_base)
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
                .text_color(rgb(theme::text_soft()))
                .child(title.to_string()),
        )
        .child(
            div()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::faint()))
                .child(hint.to_string()),
        )
        .into_any_element()
}

fn quick_look_body(
    entry: &EntryInfo,
    cx: &mut Context<ExplorerApp>,
) -> (QuickLookBody, Option<PreviewJob>) {
    if entry.kind == EntryKind::Directory {
        return (QuickLookBody::Folder, None);
    }
    // Files inside an archive are unpacked to a temp file first, so every
    // previewer works on them the same way as on a normal file.
    let disk_path: PathBuf = if dfe_vfs::is_inside_archive(&entry.path) {
        match dfe_vfs::archive::materialize(&entry.path) {
            Ok(path) => path,
            Err(error) => return (QuickLookBody::Error(error), None),
        }
    } else if dfe_vfs::is_inside_recycle(&entry.path) {
        match dfe_vfs::recycle_disk_path(&entry.path) {
            Some(path) => path,
            None => {
                return (
                    QuickLookBody::Error("Recycled item is missing".into()),
                    None,
                );
            }
        }
    } else if dfe_vfs::is_remote_path(&entry.path) {
        match dfe_vfs::materialize_remote(&entry.path) {
            Ok(path) => path,
            Err(error) => return (QuickLookBody::Error(error), None),
        }
    } else {
        PathBuf::from(&entry.path)
    };
    let extension = entry
        .extension
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let extension = extension.as_str();
    if IMAGE_EXTENSIONS.contains(&extension) {
        return (
            QuickLookBody::Image(ImageState::Loading),
            Some(PreviewJob::Image {
                path: disk_path.clone(),
            }),
        );
    }
    if extension == "pdf" {
        return (
            QuickLookBody::Pdf {
                image: ImageState::Loading,
                page: 0,
                pages: 0,
            },
            Some(PreviewJob::Pdf {
                path: disk_path.clone(),
                page: 0,
            }),
        );
    }
    if FONT_EXTENSIONS.contains(&extension) {
        let body = match open_font(&disk_path, cx) {
            Ok(body) => body,
            Err(error) => QuickLookBody::Error(error),
        };
        return (body, None);
    }
    if TABLE_EXTENSIONS.contains(&extension) {
        return match dfe_vfs::load_csv(&disk_path) {
            Ok(table) => (QuickLookBody::Csv(table), None),
            Err(error) => (QuickLookBody::Error(error), None),
        };
    }
    if extension == "eml" {
        use std::io::Read;
        const MAIL_MAX: u64 = 4 << 20;
        let mut bytes = Vec::new();
        let outcome = std::fs::File::open(&disk_path)
            .and_then(|file| file.take(MAIL_MAX).read_to_end(&mut bytes));
        return match outcome
            .map_err(|error| error.to_string())
            .and_then(|_| dfe_vfs::parse_eml(&bytes))
        {
            Ok(mail) => (QuickLookBody::Email(mail), None),
            Err(error) => (QuickLookBody::Error(error), None),
        };
    }
    if DOCUMENT_EXTENSIONS.contains(&extension) {
        return match std::fs::read(&disk_path)
            .map_err(|error| error.to_string())
            .and_then(|bytes| dfe_vfs::preview_extra::docx_text(&bytes))
        {
            Ok(text) => (QuickLookBody::Document(text), None),
            Err(error) => (QuickLookBody::Error(error), None),
        };
    }
    if ARCHIVE_EXTENSIONS.contains(&extension) {
        let disk = disk_path.to_string_lossy().to_string();
        if let Ok(entries) = dfe_vfs::archive::list_archive_entries(&disk, 5000) {
            return (QuickLookBody::Archive(entries), None);
        }
    }
    if AUDIO_EXTENSIONS.contains(&extension) {
        return (
            QuickLookBody::Audio(ImageState::Loading),
            Some(PreviewJob::Media {
                path: disk_path.clone(),
                video: false,
            }),
        );
    }
    if VIDEO_EXTENSIONS.contains(&extension) {
        return (
            QuickLookBody::Video(ImageState::Loading),
            Some(PreviewJob::Media {
                path: disk_path.clone(),
                video: true,
            }),
        );
    }
    const LIMIT: u64 = 64 * 1024;
    let truncated = entry.size > LIMIT;
    let bytes = if truncated {
        match std::fs::File::open(&disk_path) {
            Ok(file) => {
                use std::io::Read;
                let mut buffer = Vec::new();
                match file.take(LIMIT).read_to_end(&mut buffer) {
                    Ok(_) => buffer,
                    Err(error) => return (QuickLookBody::Error(error.to_string()), None),
                }
            }
            Err(error) => return (QuickLookBody::Error(error.to_string()), None),
        }
    } else {
        match std::fs::read(&disk_path) {
            Ok(bytes) => bytes,
            Err(error) => return (QuickLookBody::Error(error.to_string()), None),
        }
    };
    if bytes.iter().take(8192).any(|byte| *byte == 0) {
        return match dfe_vfs::hex_head(&disk_path, HEX_HEAD) {
            Ok((head, total)) => (
                QuickLookBody::Hex {
                    bytes: Arc::new(head),
                    total,
                },
                None,
            ),
            Err(_) => (QuickLookBody::Binary, None),
        };
    }
    let body = match String::from_utf8(bytes) {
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
        Err(_) => match dfe_vfs::hex_head(&disk_path, HEX_HEAD) {
            Ok((head, total)) => QuickLookBody::Hex {
                bytes: Arc::new(head),
                total,
            },
            Err(_) => QuickLookBody::Binary,
        },
    };
    (body, None)
}

// --- Font preview -----------------------------------------------------------

struct FontInfo {
    family: String,
    style: String,
    glyphs: u16,
}

/// Family and style names (English when the font has several) and glyph count.
fn read_font_info(data: &[u8]) -> Option<FontInfo> {
    let face = ttf_parser::Face::parse(data, 0).ok()?;
    let name = |ids: &[u16]| {
        for id in ids {
            let mut fallback = None;
            for entry in face
                .names()
                .into_iter()
                .filter(|entry| entry.name_id == *id)
            {
                if let Some(text) = entry.to_string() {
                    if entry.language_id == 0x0409 {
                        return Some(text);
                    }
                    fallback.get_or_insert(text);
                }
            }
            if fallback.is_some() {
                return fallback;
            }
        }
        None
    };
    let family = name(&[
        ttf_parser::name_id::TYPOGRAPHIC_FAMILY,
        ttf_parser::name_id::FAMILY,
    ])?;
    let style = name(&[
        ttf_parser::name_id::TYPOGRAPHIC_SUBFAMILY,
        ttf_parser::name_id::SUBFAMILY,
    ])
    .unwrap_or_default();
    Some(FontInfo {
        family,
        style,
        glyphs: face.number_of_glyphs(),
    })
}

fn open_font(path: &Path, cx: &mut Context<ExplorerApp>) -> Result<QuickLookBody, String> {
    let data = std::fs::read(path).map_err(|error| error.to_string())?;
    let info =
        read_font_info(&data).ok_or_else(|| "This font file could not be read".to_string())?;
    cx.text_system()
        .add_fonts(vec![Cow::Owned(data)])
        .map_err(|error| format!("The font could not be loaded: {error}"))?;
    Ok(QuickLookBody::Font {
        family: info.family,
        style: info.style,
        glyphs: info.glyphs,
    })
}

const FONT_SAMPLE: &str =
    "The quick brown fox jumps over the lazy dog. 0123456789 Çç Ğğ İı Öö Şş Üü";

fn font_preview(family: &str, style: &str, glyphs: u16, id_base: &'static str) -> AnyElement {
    let style_label = if style.trim().is_empty() {
        "Regular"
    } else {
        style
    };
    let mut column = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(px(theme::FONT_HEADLINE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::text()))
                        .child(family.to_string()),
                )
                .child(
                    div()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::faint()))
                        .child(format!("{style_label} · {glyphs} glyphs")),
                ),
        )
        .child(
            div()
                .font_family(family.to_string())
                .text_size(px(26.))
                .text_color(rgb(theme::text()))
                .whitespace_normal()
                .child(FONT_SAMPLE),
        );
    for size in [12.0f32, 16., 22., 32., 48., 64.] {
        column = column.child(
            div()
                .flex()
                .items_baseline()
                .gap_3()
                .child(
                    div()
                        .w(px(30.))
                        .flex_none()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::faint()))
                        .child(format!("{size:.0}")),
                )
                .child(
                    div()
                        .font_family(family.to_string())
                        .text_size(px(size))
                        .line_height(relative(1.25))
                        .text_color(rgb(theme::text()))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .child(FONT_SAMPLE),
                ),
        );
    }
    scroll_body(column.into_any_element(), id_base)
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

fn markdown_preview(text: &str, id_base: &'static str) -> AnyElement {
    let rtl = dfe_vfs::has_rtl(text);
    let blocks = parse_markdown(text);
    if blocks.is_empty() {
        return scroll_body(
            div()
                .text_size(px(theme::FONT_META))
                .text_color(rgb(theme::faint()))
                .child("This Markdown file is empty.")
                .into_any_element(),
            id_base,
        );
    }
    let mut column = div()
        .flex()
        .flex_col()
        .gap_2()
        .text_color(rgb(theme::text_soft()))
        .text_size(px(theme::FONT_BODY))
        .line_height(relative(1.5))
        .when(rtl, |column| column.rtl().text_align(TextAlign::Right));
    for block in blocks {
        column = column.child(markdown_block(block));
    }
    scroll_body(column.into_any_element(), id_base)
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
                .text_color(rgb(theme::text()))
                .child(text)
                .into_any_element()
        }
        MdBlock::Paragraph(text) => div().child(text).into_any_element(),
        MdBlock::Code(code) => div()
            .p_3()
            .rounded(px(theme::RADIUS_MD))
            .bg(rgba(theme::border_soft()))
            .border_1()
            .border_color(rgba(theme::border()))
            .font_family(theme::MONO_FONT)
            .text_size(px(theme::FONT_META))
            .text_color(rgb(theme::text_soft()))
            .whitespace_normal()
            .child(StyledText::new(code.clone()).with_highlights(highlight_code(&code)))
            .into_any_element(),
        MdBlock::Quote(text) => div()
            .pl_3()
            .border_l_2()
            .border_color(rgba(theme::border_strong()))
            .text_color(rgb(theme::muted()))
            .child(text)
            .into_any_element(),
        MdBlock::Bullet(text) => div()
            .flex()
            .gap_2()
            .child(div().flex_none().text_color(rgb(theme::faint())).child("•"))
            .child(div().flex_1().min_w_0().whitespace_normal().child(text))
            .into_any_element(),
        MdBlock::Ordered(index, text) => div()
            .flex()
            .gap_2()
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(theme::faint()))
                    .child(index),
            )
            .child(div().flex_1().min_w_0().whitespace_normal().child(text))
            .into_any_element(),
        MdBlock::Rule => div()
            .h(px(1.))
            .w_full()
            .my_1()
            .bg(rgba(theme::border()))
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

// --- Syntax colouring -------------------------------------------------------
// A light Atom One style palette tuned for the white preview panel.

const COLOR_COMMENT: u32 = 0x83858c;
const COLOR_KEYWORD: u32 = 0xa626a4;
const COLOR_STRING: u32 = 0x50a14f;
const COLOR_NUMBER: u32 = 0x986801;
const COLOR_FUNCTION: u32 = 0x4078f2;
const COLOR_TYPE: u32 = 0xc18401;

const KEYWORDS: &[&str] = &[
    "fn",
    "let",
    "mut",
    "pub",
    "use",
    "mod",
    "struct",
    "enum",
    "impl",
    "trait",
    "for",
    "in",
    "while",
    "loop",
    "match",
    "if",
    "else",
    "return",
    "break",
    "continue",
    "const",
    "static",
    "unsafe",
    "async",
    "await",
    "move",
    "ref",
    "where",
    "type",
    "crate",
    "super",
    "as",
    "dyn",
    "extern",
    "def",
    "class",
    "import",
    "from",
    "try",
    "except",
    "finally",
    "with",
    "lambda",
    "pass",
    "raise",
    "yield",
    "global",
    "nonlocal",
    "assert",
    "del",
    "and",
    "or",
    "not",
    "is",
    "elif",
    "function",
    "var",
    "new",
    "this",
    "typeof",
    "instanceof",
    "switch",
    "case",
    "default",
    "throw",
    "catch",
    "do",
    "void",
    "delete",
    "export",
    "extends",
    "implements",
    "interface",
    "package",
    "private",
    "protected",
    "public",
    "final",
    "abstract",
    "synchronized",
    "throws",
    "boolean",
    "byte",
    "char",
    "double",
    "float",
    "int",
    "long",
    "short",
    "string",
    "bool",
    "true",
    "false",
    "null",
    "nil",
    "None",
    "True",
    "False",
    "func",
    "defer",
    "go",
    "chan",
    "map",
    "range",
    "select",
    "then",
    "fi",
    "esac",
    "local",
    "echo",
    "done",
    "elif",
    "foreach",
    "and",
    "or",
    "xor",
    "begin",
    "end",
    "require",
    "include",
    "eval",
    "lambda",
    "SET",
    "SELECT",
    "FROM",
    "WHERE",
    "INSERT",
    "UPDATE",
    "DELETE",
    "CREATE",
    "TABLE",
    "JOIN",
    "not",
    "in",
    "is",
    "None",
    "self",
];

fn token_style(color: u32) -> HighlightStyle {
    HighlightStyle::from(rgb(color))
}

#[cfg(test)]
fn token_color(color: u32) -> Option<gpui::Hsla> {
    HighlightStyle::from(rgb(color)).color
}

/// Tokenizes `text` and returns sorted, non-overlapping byte ranges with a
/// colour each. Plain text is left out, so it keeps the inherited colour.
fn highlight_code(text: &str) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut ranges = Vec::new();
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let rest = &text[index..];
        let byte = bytes[index];
        // Line comments: `//` and `#` (but not Rust attributes or shebangs).
        if rest.starts_with("//")
            || rest.starts_with("#") && !rest.starts_with("#[") && !rest.starts_with("#!")
        {
            let end = rest
                .find('\n')
                .map(|offset| index + offset)
                .unwrap_or(bytes.len());
            ranges.push((index..end, token_style(COLOR_COMMENT)));
            index = end;
            continue;
        }
        if rest.starts_with("/*") {
            let end = rest[2..]
                .find("*/")
                .map(|offset| index + 2 + offset + 2)
                .unwrap_or(bytes.len());
            ranges.push((index..end, token_style(COLOR_COMMENT)));
            index = end;
            continue;
        }
        // String literals: "...", '...', `...` with backslash escapes.
        if byte == b'"' || byte == b'\'' || byte == b'`' {
            let quote = byte;
            let mut cursor = index + 1;
            let mut end = bytes.len();
            while cursor < bytes.len() {
                let current = bytes[cursor];
                if current == b'\\' {
                    cursor += 2;
                    continue;
                }
                if current == quote {
                    end = cursor + 1;
                    break;
                }
                if current == b'\n' && quote != b'`' {
                    end = cursor;
                    break;
                }
                cursor += 1;
            }
            if end > index + 1 {
                ranges.push((index..end, token_style(COLOR_STRING)));
            }
            index = end;
            continue;
        }
        // Numbers: 42, 3.14, 0xff, 1_000.
        if byte.is_ascii_digit() {
            let mut end = index + 1;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric()
                    || bytes[end] == b'_'
                    || bytes[end] == b'.'
                        && end + 1 < bytes.len()
                        && bytes[end + 1].is_ascii_digit())
            {
                end += 1;
            }
            ranges.push((index..end, token_style(COLOR_NUMBER)));
            index = end;
            continue;
        }
        // Identifiers: keywords, function calls and type names.
        if byte.is_ascii_alphabetic() || byte == b'_' {
            let mut end = index + 1;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            let word = &text[index..end];
            let next = text[end..].trim_start().as_bytes().first().copied();
            if KEYWORDS.contains(&word) {
                ranges.push((index..end, token_style(COLOR_KEYWORD)));
            } else if next == Some(b'(') {
                ranges.push((index..end, token_style(COLOR_FUNCTION)));
            } else if word.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                ranges.push((index..end, token_style(COLOR_TYPE)));
            }
            index = end;
            continue;
        }
        // Step over one character (multi-byte safe).
        index += rest.chars().next().map(char::len_utf8).unwrap_or(1);
    }
    ranges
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
    fn code_colors_keywords_functions_strings_and_comments() {
        let source = "fn main() {\n    let s = \"hi\"; // note\n}";
        let ranges = highlight_code(source);
        let color_at = |needle: &str| {
            let start = source.find(needle).unwrap();
            let range = ranges
                .iter()
                .find(|(range, _)| range.start == start && range.end >= start + needle.len())
                .unwrap_or_else(|| panic!("no range for {needle}"));
            range.1.color
        };
        assert_eq!(color_at("fn"), token_color(COLOR_KEYWORD));
        assert_eq!(color_at("main"), token_color(COLOR_FUNCTION));
        assert_eq!(color_at("\"hi\""), token_color(COLOR_STRING));
        assert_eq!(color_at("// note"), token_color(COLOR_COMMENT));
        // Ranges are sorted and never overlap.
        for pair in ranges.windows(2) {
            assert!(pair[0].0.end <= pair[1].0.start);
        }
    }

    #[test]
    fn code_leaves_rust_attributes_and_plain_words_alone() {
        let source = "#[derive(Clone)]\nString name = value;";
        let ranges = highlight_code(source);
        assert!(!ranges.iter().any(|(range, _)| range.start == 0));
        let string_start = source.find("String").unwrap();
        assert!(ranges.iter().any(|(range, style)| {
            range.start == string_start && style.color == token_color(COLOR_TYPE)
        }));
        let value_start = source.find("value").unwrap();
        assert!(!ranges.iter().any(|(range, _)| range.start == value_start));
    }

    #[test]
    fn code_handles_unicode_without_breaking_ranges() {
        let source = "let label = \"héllo wörld\";\n";
        let ranges = highlight_code(source);
        for (range, _) in &ranges {
            assert!(source.is_char_boundary(range.start));
            assert!(source.is_char_boundary(range.end));
        }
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
