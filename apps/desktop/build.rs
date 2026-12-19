//! Links the Windows build against libmpv and puts its DLL next to the exe.
//!
//! The mpv dev files (libmpv-2.dll + mpv.lib) live outside git, in
//! `target/mpvdev` or the folder named by `MPV_DIR`, so the repository stays
//! source-only. Release packaging copies the same DLL beside the app.

use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=MPV_DIR");
    println!("cargo:rerun-if-changed=build.rs");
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
    let Some(dir) = candidates
        .into_iter()
        .find(|dir| dir.join("mpv.lib").is_file())
    else {
        println!("cargo:warning=libmpv not found: set MPV_DIR or put mpv.lib and libmpv-2.dll in target/mpvdev");
        return;
    };
    println!("cargo:rustc-link-search=native={}", dir.display());
    let dll = dir.join("libmpv-2.dll");
    if !dll.is_file() {
        return;
    }
    // Copy next to the built exe so the app runs without touching PATH.
    if let Ok(out) = std::env::var("OUT_DIR") {
        let mut profile_dir = PathBuf::from(out);
        for _ in 0..3 {
            if let Some(parent) = profile_dir.parent() {
                profile_dir = parent.to_path_buf();
            }
        }
        if profile_dir.is_dir() {
            let target = profile_dir.join("libmpv-2.dll");
            let stale = match (std::fs::metadata(&target), std::fs::metadata(&dll)) {
                (Ok(target_info), Ok(dll_info)) => target_info.len() != dll_info.len(),
                _ => true,
            };
            if stale {
                let _ = std::fs::copy(&dll, target);
            }
        }
    }
}
