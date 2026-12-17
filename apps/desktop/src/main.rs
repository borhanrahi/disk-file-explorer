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
    if let Some(code) = clean_helper() {
        std::process::exit(code);
    }
    if let Some(code) = health_helper() {
        std::process::exit(code);
    }
    let args: Vec<String> = std::env::args().collect();
    let replace = args.iter().any(|arg| arg == "--replace");
    if !dfe_vfs::claim_single_instance(replace) {
        dfe_vfs::focus_existing_window();
        return;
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

/// `--clean-worker <job.json> <out.json>`: run the admin-only rules the
/// unelevated scan found, with the guards the parent computed.
/// `--clean-wipe <root> <out>`: overwrite the free space of one volume.
fn clean_helper() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    if let Some(index) = args.iter().position(|arg| arg == "--clean-worker") {
        let (Some(job), Some(out)) = (args.get(index + 1), args.get(index + 2)) else {
            return Some(1);
        };
        let ok = dfe_vfs::clean::run_worker_job(
            std::path::Path::new(job),
            std::path::Path::new(out),
        )
        .is_ok();
        return Some(if ok { 0 } else { 1 });
    }
    if let Some(index) = args.iter().position(|arg| arg == "--clean-wipe") {
        let (Some(root), Some(out)) = (args.get(index + 1), args.get(index + 2)) else {
            return Some(1);
        };
        let ok = dfe_vfs::clean::wipe_free_space_worker(root, std::path::Path::new(out)).is_ok();
        return Some(if ok { 0 } else { 1 });
    }
    None
}

/// `--health-helper <out.json>`: query the drive reliability counters with
/// the rights this process was started with and hand the drives back to the
/// waiting window.
fn health_helper() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    let index = args.iter().position(|arg| arg == "--health-helper")?;
    let out = args.get(index + 1)?;
    Some(if dfe_vfs::run_health_helper(std::path::Path::new(out)) {
        0
    } else {
        1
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
