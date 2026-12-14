use std::path::PathBuf;

use dfe_core::Location;

/// The user's home directory, used as the default landing spot.
pub fn home_path() -> Option<String> {
    dirs::home_dir().map(|p| p.to_string_lossy().to_string())
}

/// Sidebar-worthy known folders that actually exist on this machine.
pub fn known_locations() -> Vec<Location> {
    let mut out = Vec::new();
    push(&mut out, "home", "Home", dirs::home_dir(), "user");
    push(&mut out, "desktop", "Desktop", dirs::desktop_dir(), "user");
    push(&mut out, "downloads", "Downloads", dirs::download_dir(), "user");
    push(&mut out, "documents", "Documents", dirs::document_dir(), "user");
    push(&mut out, "pictures", "Pictures", dirs::picture_dir(), "media");
    push(&mut out, "music", "Music", dirs::audio_dir(), "media");
    push(&mut out, "videos", "Videos", dirs::video_dir(), "media");
    out
}

fn push(out: &mut Vec<Location>, id: &str, label: &str, path: Option<PathBuf>, kind: &str) {
    if let Some(path) = path.filter(|p| p.exists()) {
        out.push(Location {
            id: id.to_string(),
            label: label.to_string(),
            path: path.to_string_lossy().to_string(),
            kind: kind.to_string(),
        });
    }
}

/// Well-known junk folders that exist on this machine, worth a quick scan.
pub fn junk_locations() -> Vec<Location> {
    let mut out = Vec::new();
    let mut push_dir = |id: &str, label: &str, kind: &str, path: PathBuf| {
        if path.is_dir() {
            out.push(Location {
                id: id.to_string(),
                label: label.to_string(),
                path: path.to_string_lossy().to_string(),
                kind: kind.to_string(),
            });
        }
    };
    push_dir("temp", "Temp files", "app", std::env::temp_dir());
    if let Some(home) = dirs::home_dir() {
        push_dir(
            "cargo-cache",
            "Cargo registry",
            "app",
            home.join(".cargo").join("registry").join("cache"),
        );
        push_dir(
            "cargo-git",
            "Cargo checkouts",
            "app",
            home.join(".cargo").join("git").join("checkouts"),
        );
    }
    if let Some(local) = dirs::data_local_dir() {
        push_dir("d3d-cache", "Shader cache", "system", local.join("D3DSCache"));
        push_dir(
            "nv-cache",
            "NVIDIA cache",
            "app",
            local.join("NVIDIA").join("DXCache"),
        );
        push_dir(
            "crash-dumps",
            "Crash dumps",
            "system",
            local.join("CrashDumps"),
        );
    }
    #[cfg(windows)]
    if let Some(windir) = std::env::var_os("WINDIR") {
        let windir = PathBuf::from(windir);
        push_dir("win-temp", "Windows temp", "system", windir.join("Temp"));
        push_dir(
            "win-update",
            "Update cache",
            "system",
            windir.join("SoftwareDistribution").join("Download"),
        );
        if let Some(system) = windir.parent() {
            push_dir("windows-old", "Windows.old", "system", system.join("Windows.old"));
        }
    }
    out
}
