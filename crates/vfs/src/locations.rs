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
