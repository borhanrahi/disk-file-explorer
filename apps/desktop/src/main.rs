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
    if let Some(code) = scan_helper() {
        std::process::exit(code);
    }
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(run);
}

/// `--mft-helper <target> <out>`: read the volume as a short-lived elevated
/// helper and hand the tree back to the waiting window. No window opens, so
/// the app never restarts and never loses the page it was on.
fn scan_helper() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    let index = args.iter().position(|arg| arg == "--mft-helper")?;
    let target = args.get(index + 1)?;
    let out = args.get(index + 2)?;
    let result = dfe_vfs::scan_fresh(target, None);
    let text = dfe_vfs::cache::encode_public(&result);
    Some(match std::fs::write(out, text) {
        Ok(()) => 0,
        Err(_) => 1,
    })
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
