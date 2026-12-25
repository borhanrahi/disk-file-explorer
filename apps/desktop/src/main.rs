// Release builds are a GUI app on Windows: no console window behind the
// window. Debug builds keep the console for logs. The helper/CLI modes still
// print when started from a terminal because they inherit its handles.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod i18n;
mod icons;
mod state;
mod theme;
mod tray;
mod ui;

use std::borrow::Cow;

use gpui::{
    App, AppContext, Bounds, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};

fn main() {
    if let Some(code) = cli() {
        std::process::exit(code);
    }
    if let Some(code) = restore_point_helper() {
        std::process::exit(code);
    }
    if let Some(code) = share_helper() {
        std::process::exit(code);
    }
    if let Some(code) = scan_helper() {
        std::process::exit(code);
    }
    if let Some(code) = clean_helper() {
        std::process::exit(code);
    }
    if let Some(code) = health_helper() {
        std::process::exit(code);
    }
    if let Some(code) = convert_cli() {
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

/// `--version` and `--help`: the command line without opening a window.
fn cli() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--version" || arg == "-V") {
        println!("RustEx {}", env!("CARGO_PKG_VERSION"));
        return Some(0);
    }
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!(
            "RustEx {} - a native file manager and disk toolkit",
            env!("CARGO_PKG_VERSION")
        );
        println!();
        println!("Usage: rustex [folder]        open the app, optionally in a folder");
        println!("       rustex --version       print the version");
        println!("       rustex --help          this text");
        println!("       rustex --play <file>   open the media engine on a file");
        println!("       rustex --disk-analyzer <path>   open the disk analyzer");
        println!("       rustex --junk-cleaner  open the junk cleaner");
        println!("       rustex --uninstaller   open the uninstaller");
        println!("       rustex --convert --to <fmt> <file>...   convert files");
        return Some(0);
    }
    None
}

/// `--restore-point <description>`: make a System Restore checkpoint, elevated.
fn restore_point_helper() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    let index = args.iter().position(|arg| arg == "--restore-point")?;
    let description = args.get(index + 1).map(String::as_str).unwrap_or("RustEx");
    Some(match dfe_vfs::cleanup::create_restore_point(description) {
        Ok(()) => 0,
        Err(_) => 1,
    })
}

/// `--share-helper add <folder> <name>` or `--share-helper remove <name>`:
/// create or drop a network share with the rights the UAC prompt grants.
/// Runs elevated and exits without opening a window.
fn share_helper() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    let index = args.iter().position(|arg| arg == "--share-helper")?;
    let result = match args.get(index + 1).map(String::as_str) {
        Some("add") => match (args.get(index + 2), args.get(index + 3)) {
            (Some(path), Some(name)) => {
                dfe_vfs::properties::add_share(std::path::Path::new(path), name)
            }
            _ => return Some(2),
        },
        Some("remove") => match args.get(index + 2) {
            Some(name) => dfe_vfs::properties::remove_share(name),
            None => return Some(2),
        },
        Some("access") => match (args.get(index + 2), args.get(index + 3)) {
            (Some(name), Some(level)) => {
                dfe_vfs::properties::set_share_access(name, level == "write")
            }
            _ => return Some(2),
        },
        _ => return Some(2),
    };
    Some(if result.is_ok() { 0 } else { 1 })
}

/// `--mft-helper <target> <out>`: read the volume as a short-lived elevated
/// helper and hand the tree back to the waiting window. No window opens, so
/// the app never restarts and never loses the page it was on.
fn scan_helper() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    let index = args.iter().position(|arg| arg == "--mft-helper")?;
    let target = args.get(index + 1)?;
    let out = args.get(index + 2)?;
    let result = dfe_vfs::scan_mft_subtree_indexed(target, None)
        .unwrap_or_else(|| dfe_vfs::scan_fresh(target, None));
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
        let ok =
            dfe_vfs::clean::run_worker_job(std::path::Path::new(job), std::path::Path::new(out))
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

/// `--convert --to <fmt> <file>...`: convert files without a window and print
/// each finished path. Exits 1 when any file failed.
fn convert_cli() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    let start = args.iter().position(|arg| arg == "--convert")?;
    let mut target_ext: Option<String> = None;
    let mut files: Vec<String> = Vec::new();
    let mut index = start + 1;
    while index < args.len() {
        if args[index] == "--to" {
            target_ext = args.get(index + 1).cloned();
            index += 2;
        } else {
            files.push(args[index].clone());
            index += 1;
        }
    }
    let Some(target_ext) = target_ext else {
        eprintln!("usage: rustex --convert --to <fmt> <file>...");
        return Some(2);
    };
    if files.is_empty() {
        eprintln!("usage: rustex --convert --to <fmt> <file>...");
        return Some(2);
    }
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut failed = 0usize;
    for file in &files {
        let formats = dfe_vfs::convert::targets_for(file);
        let Some(format) = formats
            .iter()
            .find(|format| format.ext == target_ext)
            .copied()
        else {
            eprintln!("{file}: cannot convert to {target_ext}");
            failed += 1;
            continue;
        };
        match dfe_vfs::convert::convert_one(std::path::Path::new(file), format, &cancel) {
            Ok(target) => println!("{}", target.display()),
            Err(error) => {
                eprintln!("{file}: {error}");
                failed += 1;
            }
        }
    }
    Some(if failed == 0 { 0 } else { 1 })
}

fn run(cx: &mut App) {
    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(include_bytes!("../assets/fonts/InstrumentSans.ttf") as &[u8]),
            Cow::Borrowed(include_bytes!("../assets/fonts/Mulish.ttf") as &[u8]),
            Cow::Borrowed(include_bytes!("../assets/fonts/SourceCodePro.ttf") as &[u8]),
        ])
        .expect("embedded fonts");
    // A folder handed over by the shell (Explorer menu, a second launch) is
    // exactly one path argument; anything else is a mode flag.
    let start = std::env::args()
        .skip(1)
        .collect::<Vec<String>>()
        .as_slice()
        .first()
        .filter(|arg| !arg.starts_with('-'))
        .filter(|arg| std::path::Path::new(arg).exists())
        .cloned();
    let bounds = Bounds::centered(None, size(px(1360.), px(860.)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("RustEx".into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        move |window, cx| match start {
            Some(path) => cx.new(move |cx| app::ExplorerApp::new_window(window, cx, path)),
            None => cx.new(|cx| app::ExplorerApp::new(window, cx)),
        },
    )
    .unwrap();
    cx.activate(true);
}
