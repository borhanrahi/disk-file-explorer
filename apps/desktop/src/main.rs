mod app;
mod icons;
mod state;
mod theme;
mod ui;

use std::borrow::Cow;

use gpui::{
    App, AppContext, Bounds, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};

fn main() {
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(run);
}

fn run(cx: &mut App) {
    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(include_bytes!("../assets/fonts/InstrumentSans.ttf") as &[u8]),
            Cow::Borrowed(include_bytes!("../assets/fonts/Mulish.ttf") as &[u8]),
            Cow::Borrowed(include_bytes!("../assets/fonts/SourceCodePro.ttf") as &[u8]),
        ])
        .expect("embedded fonts");
    let bounds = Bounds::centered(None, size(px(1360.), px(860.)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Disk File Explorer".into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        |window, cx| cx.new(|cx| app::ExplorerApp::new(window, cx)),
    )
    .unwrap();
    cx.activate(true);
}
