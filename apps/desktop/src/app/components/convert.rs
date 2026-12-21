//! Convert: pick a target format for the selected files. Conversions run in
//! the background, write next to the original and never overwrite.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dfe_vfs::convert::{ConvertOutcome, TargetFormat, convert_many, targets_for};
use gpui::{
    ClickEvent, Context, Div, FontWeight, ParentElement, Stateful, StatefulInteractiveElement,
    Styled, div, prelude::*, px, rgb, rgba,
};

use crate::app::ExplorerApp;
use crate::icons;
use crate::{theme, ui};

pub(crate) struct ConvertState {
    pub(crate) files: Vec<String>,
    pub(crate) targets: Vec<TargetFormat>,
    pub(crate) running: bool,
    pub(crate) cancel: Option<Arc<AtomicBool>>,
    pub(crate) results: Vec<ConvertOutcome>,
    /// Probed once when the panel opens, not every frame.
    pub(crate) ffmpeg: bool,
}

impl ExplorerApp {
    /// Open the Convert panel for the selected files.
    pub(crate) fn has_convertible_selection(&self) -> bool {
        self.pane().selection.iter().any(|path| {
            Path::new(path).is_file() && !dfe_vfs::convert::targets_for(path).is_empty()
        })
    }

    pub(crate) fn open_convert(&mut self, cx: &mut Context<Self>) {
        let files: Vec<String> = self
            .pane()
            .selection
            .iter()
            .filter(|path| Path::new(path).is_file())
            .cloned()
            .collect();
        if files.is_empty() {
            self.notice = Some("Select one or more files to convert".to_string());
            cx.notify();
            return;
        }
        let targets = common_targets(&files);
        self.convert = Some(ConvertState {
            files,
            targets,
            running: false,
            cancel: None,
            results: Vec::new(),
            ffmpeg: dfe_vfs::convert::ffmpeg_available(),
        });
        cx.notify();
    }

    fn start_convert(&mut self, format: TargetFormat, cx: &mut Context<Self>) {
        let Some(state) = &self.convert else {
            return;
        };
        if state.running {
            return;
        }
        let files = state.files.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        if let Some(state) = &mut self.convert {
            state.running = true;
            state.cancel = Some(cancel.clone());
            state.results.clear();
        }
        self.convert_task = Some(cx.spawn(async move |this, cx| {
            let worker_cancel = cancel.clone();
            let outcomes = cx
                .background_spawn(
                    async move { convert_many(&files, format, &worker_cancel, |_, _| {}) },
                )
                .await;
            this.update(cx, |this, cx| {
                this.convert_task = None;
                let converted = outcomes.iter().filter(|outcome| outcome.ok()).count();
                let failed = outcomes.len() - converted;
                if let Some(state) = &mut this.convert {
                    state.running = false;
                    state.cancel = None;
                    state.results = outcomes;
                }
                this.notice = Some(if failed == 0 {
                    format!("Converted {converted} file(s) to {}", format.label)
                } else {
                    format!("Converted {converted}, {failed} failed")
                });
                for pane in &mut this.panes {
                    for tab in &mut pane.tabs {
                        let _ = tab.load();
                    }
                }
                this.refresh_visible();
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(crate) fn convert_modal(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(state) = &self.convert else {
            return div().id("convert-empty");
        };
        let files = state.files.clone();
        let targets = state.targets.clone();
        let running = state.running;
        let results = state.results.clone();
        let ffmpeg = state.ffmpeg;
        let needs_ffmpeg = targets.iter().any(|target| {
            matches!(
                target.family,
                dfe_vfs::convert::ConvertFamily::Audio | dfe_vfs::convert::ConvertFamily::Video
            )
        });

        let mut target_rows = Vec::new();
        let mut last_family = None;
        for (index, format) in targets.iter().enumerate() {
            if last_family != Some(format.family) {
                last_family = Some(format.family);
                target_rows.push(
                    div()
                        .pt_2()
                        .text_size(px(theme::FONT_TINY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::faint()))
                        .child(format.family.label().to_uppercase())
                        .into_any_element(),
                );
            }
            let format = *format;
            let blocked = running
                || (needs_ffmpeg
                    && !ffmpeg
                    && matches!(
                        format.family,
                        dfe_vfs::convert::ConvertFamily::Audio
                            | dfe_vfs::convert::ConvertFamily::Video
                    ));
            target_rows.push(
                div()
                    .id(("convert-target", index))
                    .h(px(28.))
                    .px_2()
                    .rounded(px(theme::RADIUS_SM))
                    .border_1()
                    .border_color(rgba(theme::accent_alpha(if blocked { 0x18 } else { 0x40 })))
                    .bg(rgba(theme::accent_wash()))
                    .flex()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(if blocked {
                        theme::faint()
                    } else {
                        theme::accent_soft()
                    }))
                    .when(!blocked, |chip| {
                        chip.hover(|style| style.bg(rgba(theme::accent_alpha(0x26))))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.start_convert(format, cx);
                            }))
                    })
                    .child(icons::icon(icons::ROTATE_CW, 12., theme::accent_soft()))
                    .child(format.label.to_string())
                    .into_any_element(),
            );
        }

        let mut result_rows = Vec::new();
        for (index, outcome) in results.iter().enumerate() {
            let name = Path::new(&outcome.source)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| outcome.source.clone());
            let (icon, color, text) = match (&outcome.target, &outcome.error) {
                (Some(target), _) => (
                    icons::CHECK,
                    theme::emerald(),
                    Path::new(target)
                        .file_name()
                        .map(|name| name.to_string_lossy().to_string())
                        .unwrap_or_else(|| target.clone()),
                ),
                (None, Some(error)) => (icons::X, theme::rose(), error.clone()),
                (None, None) => (icons::INFO, theme::muted(), "Nothing done".to_string()),
            };
            result_rows.push(
                div()
                    .id(("convert-result", index))
                    .flex()
                    .items_center()
                    .gap_2()
                    .py_0p5()
                    .text_size(px(theme::FONT_META))
                    .child(icons::icon(icon, 12., color))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(theme::text_soft()))
                            .child(name),
                    )
                    .child(icons::icon(icons::ARROW_RIGHT, 11., theme::faint()))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(theme::faint()))
                            .child(text),
                    )
                    .into_any_element(),
            );
        }

        let file_label = if files.len() == 1 {
            Path::new(&files[0])
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| files[0].clone())
        } else {
            format!("{} files", files.len())
        };

        div()
            .id("convert-scrim")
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
                if this.convert.as_ref().is_some_and(|state| state.running) {
                    if let Some(cancel) = this.convert.as_ref().and_then(|state| state.cancel.clone()) {
                        cancel.store(true, Ordering::Relaxed);
                    }
                } else {
                    this.convert = None;
                }
                cx.notify();
            }))
            .child(
                div()
                    .id("convert-panel")
                    .w(px((self.window_width - 48.).min(520.)))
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
                            .child(icons::icon(icons::ROTATE_CW, 16., theme::accent()))
                            .child(
                                div()
                                    .font_family(theme::DISPLAY_FONT)
                                    .text_size(px(theme::FONT_HEADLINE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::text()))
                                    .child("Convert"),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(theme::FONT_META))
                                    .text_color(rgb(theme::faint()))
                                    .child(file_label),
                            )
                            .child(div().flex_1())
                            .child(
                                div()
                                    .id("convert-close")
                                    .size(px(26.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgba(theme::hover_strong())))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        if !this.convert.as_ref().is_some_and(|state| state.running) {
                                            this.convert = None;
                                        }
                                        cx.notify();
                                    }))
                                    .child(icons::icon(icons::X, 13., theme::muted())),
                            ),
                    )
                    .child(
                        div()
                            .id("convert-targets")
                            .p_3()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .max_h(px((self.window_height - 220.).max(220.)))
                            .overflow_y_scroll()
                            .child(
                                div()
                                    .text_size(px(theme::FONT_LABEL))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::faint()))
                                    .child("CONVERT TO"),
                            )
                            .children(target_rows)
                            .when(targets.is_empty() && !running, |body| {
                                body.child(
                                    div()
                                        .py_4()
                                        .text_size(px(theme::FONT_UI))
                                        .text_color(rgb(theme::faint()))
                                        .child("No common target format for this selection"),
                                )
                            })
                            .when(needs_ffmpeg && !ffmpeg, |body| {
                                body.child(
                                    div()
                                        .pt_1()
                                        .text_size(px(theme::FONT_TINY))
                                        .text_color(rgb(theme::faint()))
                                        .child("Audio and video need ffmpeg on PATH"),
                                )
                            })
                            .when(running, |body| {
                                body.child(
                                    div()
                                        .pt_2()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .text_size(px(theme::FONT_META))
                                        .text_color(rgb(theme::text_soft()))
                                        .child(icons::icon(icons::ROTATE_CW, 12., theme::accent()))
                                        .child("Converting…")
                                        .child(
                                            div()
                                                .id("convert-cancel")
                                                .h(px(24.))
                                                .px_2()
                                                .rounded(px(theme::RADIUS_SM))
                                                .border_1()
                                                .border_color(rgba(theme::border()))
                                                .flex()
                                                .items_center()
                                                .cursor_pointer()
                                                .hover(|style| style.bg(rgba(theme::hover())))
                                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                    if let Some(cancel) = this
                                                        .convert
                                                        .as_ref()
                                                        .and_then(|state| state.cancel.clone())
                                                    {
                                                        cancel.store(true, Ordering::Relaxed);
                                                    }
                                                    cx.notify();
                                                }))
                                                .child("Cancel"),
                                        ),
                                )
                            })
                            .when(!result_rows.is_empty(), |body| {
                                body.child(
                                    div()
                                        .pt_2()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .children(result_rows),
                                )
                            }),
                    )
                    .child(
                        div()
                            .h(px(34.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_4()
                            .border_t_1()
                            .border_color(rgba(theme::border_soft()))
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::faint()))
                            .child("New numbered files, next to the originals - nothing is overwritten")
                            .child(div().flex_1())
                            .child(ui::kbd("esc"))
                            .child("close"),
                    ),
            )
    }
}

/// Targets every file shares, keeping the first file's order and labels.
fn common_targets(files: &[String]) -> Vec<TargetFormat> {
    let Some(first) = files.first() else {
        return Vec::new();
    };
    let mut targets = targets_for(first);
    for file in files.iter().skip(1) {
        let other = targets_for(file);
        targets.retain(|target| other.iter().any(|candidate| candidate.ext == target.ext));
    }
    targets
}
