//! Solar icons embedded at compile time and drawn as tinted SVG masks.

use gpui::{Styled, Svg, px, rgb, svg};

macro_rules! icon_set {
    ($($name:ident => $file:literal),* $(,)?) => {
        $(
            pub const $name: &[u8] = include_bytes!(concat!("../assets/icons/", $file));
        )*
    };
}

icon_set! {
    ARROW_LEFT => "arrow-left.svg",
    ARROW_RIGHT => "arrow-right.svg",
    ARROW_UP => "arrow-up.svg",
    ARROW_UP_DOWN => "arrow-up-down.svg",
    ROTATE_CW => "rotate-cw.svg",
    HOUSE => "house.svg",
    SEARCH => "search.svg",
    X => "x.svg",
    PLUS => "plus.svg",
    COPY => "copy.svg",
    CHEVRON_RIGHT => "chevron-right.svg",
    CHEVRON_DOWN => "chevron-down.svg",
    CHEVRON_UP => "chevron-up.svg",
    COMMAND => "command.svg",
    PANEL_RIGHT => "panel-right.svg",
    LAYOUT_GRID => "layout-grid.svg",
    LIST => "list.svg",
    EYE => "eye.svg",
    EYE_OFF => "eye-off.svg",
    FOLDER_SEARCH => "folder-search.svg",
    FOLDER_OPEN => "folder-open.svg",
    EXTERNAL_LINK => "external-link.svg",
    MOUSE_POINTER => "mouse-pointer-2.svg",
    SHIELD_ALERT => "shield-alert.svg",
    PENCIL => "pencil.svg",
    MONITOR => "monitor.svg",
    DOWNLOAD => "download.svg",
    FILE_TEXT => "file-text.svg",
    IMAGE => "image.svg",
    MUSIC => "music.svg",
    VIDEO => "video.svg",
    FOLDER => "folder.svg",
    HARD_DRIVE => "hard-drive.svg",
    CLAPPERBOARD => "clapperboard.svg",
    FILE => "file.svg",
    ARCHIVE => "archive.svg",
    CODE_XML => "code-xml.svg",
    BRACES => "braces.svg",
    DATABASE => "database.svg",
    TERMINAL => "terminal.svg",
    PACKAGE => "package.svg",
    BOOK_OPEN => "book-open.svg",
    FILE_JSON => "file-json.svg",
    APP_WINDOW => "app-window.svg",
    DISC_3 => "disc-3.svg",
    TYPE => "type.svg",
    TRASH_2 => "trash-2.svg",
    INFO => "info.svg",
    SCISSORS => "scissors.svg",
    CORNER_DOWN_LEFT => "corner-down-left.svg",
    CHECK => "check.svg",
    PIN => "pin.svg",
    RUSTEX => "rustex.svg",
}

/// An icon sized in logical pixels and tinted with `color`.
pub fn icon(data: &'static [u8], size: f32, color: u32) -> Svg {
    svg()
        .data(data)
        .size(px(size))
        .flex_none()
        .text_color(rgb(color))
}

/// An icon drawn in its own colours, for the multi-colour brand mark.
pub fn color_icon(data: &'static [u8], size: f32) -> Svg {
    svg().data(data).size(px(size)).flex_none()
}
