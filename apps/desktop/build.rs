//! Stages `libmpv-2.dll` for embedding into the exe.
//!
//! The mpv DLL lives outside git: in `target/mpvdev`, `apps/desktop/native/mpv`
//! or the folder named by `MPV_DIR`. Cargo embeds a copy from OUT_DIR, so the
//! repository stays source-only while the release exe needs no extra file.

use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=MPV_DIR");
    println!("cargo:rerun-if-changed=build.rs");
    // The exe icon: Windows picks it up for the window, taskbar and shortcuts.
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("app.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("embedding the app icon");
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let staged = out.join("libmpv-2.dll.zst");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| manifest.clone());
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = std::env::var_os("MPV_DIR") {
        candidates.push(PathBuf::from(dir));
    }
    candidates.push(manifest.join("native").join("mpv"));
    candidates.push(root.join("target").join("mpvdev"));
    let Some(dll) = candidates
        .into_iter()
        .map(|dir| dir.join("libmpv-2.dll"))
        .find(|path| path.is_file())
    else {
        panic!(
            "libmpv-2.dll not found: put it in target/mpvdev or set MPV_DIR to its folder"
        );
    };
    println!("cargo:rerun-if-changed={}", dll.display());
    // Store the DLL compressed: it is most of the exe's size, and the media
    // engine unpacks it once into the user data folder.
    let data = std::fs::read(&dll).expect("could not read libmpv-2.dll");
    println!("cargo:rustc-env=MPV_DLL_LEN={}", data.len());
    let compressed = zstd::encode_all(std::io::Cursor::new(&data), 12)
        .expect("could not compress libmpv-2.dll");
    if std::fs::metadata(&staged).map(|info| info.len()).ok()
        != Some(compressed.len() as u64)
    {
        std::fs::write(&staged, compressed).expect("could not stage libmpv-2.dll");
    }
}
