//! Colour tags: a small named colour kept per path, shown as a dot next to
//! the name and set from the right-click menu.

use gpui::{
    ClickEvent, Context, Div, ParentElement, StatefulInteractiveElement, Styled, div, prelude::*,
    px, rgb, rgba,
};

use crate::app::ExplorerApp;
use crate::icons;
use crate::{theme, ui};

impl ExplorerApp {
    /// The row of colour swatches shown inside the right-click menu.
    pub(crate) fn tag_row(&mut self, cx: &mut Context<Self>) -> Div {
        let current = self
            .pane()
            .selection
            .last()
            .and_then(|path| self.settings.tag_for(path))
            .map(str::to_string);
        let mut row = div()
            .px_2()
            .py_1()
            .flex()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .w(px(58.))
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::text_soft()))
                    .child("Colour tag"),
            );
        for (index, colour) in ui::TAG_COLOURS.into_iter().enumerate() {
            let selected = current.as_deref() == Some(colour);
            row = row.child(
                div()
                    .id(("tag-swatch", index))
                    .size(px(18.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .border_1()
                    .border_color(if selected {
                        rgba(theme::border_strong())
                    } else {
                        rgba(theme::border_soft())
                    })
                    .bg(rgb(ui::tag_color(colour)))
                    .hover(|style| style.border_color(rgba(theme::border_strong())))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let paths = this.pane().selection.clone();
                        let next = if selected { None } else { Some(colour) };
                        for path in &paths {
                            this.settings.set_tag(path, next);
                        }
                        dfe_vfs::settings::save(&this.settings);
                        this.notice = Some(match next {
                            Some(tag) => format!("Tagged as {}", ui::tag_label(tag)),
                            None => "Tag removed".to_string(),
                        });
                        cx.notify();
                    }))
                    .when(selected, |swatch| {
                        swatch.child(icons::icon(icons::CHECK, 10., theme::on_accent()))
                    }),
            );
        }
        row = row.child(div().flex_1()).child(
            div()
                .id("tag-clear")
                .size(px(18.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|style| style.bg(rgba(theme::hover_strong())))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    let paths = this.pane().selection.clone();
                    for path in &paths {
                        this.settings.set_tag(path, None);
                    }
                    dfe_vfs::settings::save(&this.settings);
                    this.notice = Some("Tag removed".to_string());
                    cx.notify();
                }))
                .child(icons::icon(icons::X, 11., theme::muted())),
        );
        row
    }
}
