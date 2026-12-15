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
        push_dir(
            "dev-gradle",
            "Gradle cache",
            "dev",
            home.join(".gradle").join("caches"),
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
        push_dir(
            "browser-chrome",
            "Chrome cache",
            "browser",
            local.join("Google").join("Chrome").join("User Data").join("Default").join("Cache"),
        );
        push_dir(
            "browser-edge",
            "Edge cache",
            "browser",
            local.join("Microsoft").join("Edge").join("User Data").join("Default").join("Cache"),
        );
        push_dir(
            "browser-brave",
            "Brave cache",
            "browser",
            local.join("BraveSoftware").join("Brave-Browser").join("User Data").join("Default").join("Cache"),
        );
        push_dir("dev-npm", "npm cache", "dev", local.join("npm-cache"));
        push_dir("dev-pip", "pip cache", "dev", local.join("pip").join("Cache"));
        push_dir("dev-yarn", "Yarn cache", "dev", local.join("Yarn").join("Cache"));
        push_dir("dev-go", "Go build cache", "dev", local.join("go-build"));
        push_dir(
            "thumb-cache",
            "Thumbnail cache",
            "system",
            local.join("Microsoft").join("Windows").join("Explorer"),
        );
        push_dir(
            "win-error",
            "Error reports",
            "system",
            local.join("Microsoft").join("Windows").join("WER"),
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
        push_dir("prefetch", "Prefetch data", "system", windir.join("Prefetch"));
        push_dir("win-logs", "Windows logs", "system", windir.join("Logs"));
        if let Some(system) = windir.parent() {
            push_dir("windows-old", "Windows.old", "system", system.join("Windows.old"));
        }
    }
    out
}

/// Extra folders that only a deep clean touches.
pub fn deep_junk_locations() -> Vec<Location> {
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
    if let Some(local) = dirs::data_local_dir() {
        push_dir(
            "deep-inet-cache",
            "Internet cache",
            "system",
            local.join("Microsoft").join("Windows").join("INetCache"),
        );
        push_dir(
            "deep-windows-caches",
            "Windows caches",
            "system",
            local.join("Microsoft").join("Windows").join("Caches"),
        );
        push_dir(
            "deep-nuget",
            "NuGet cache",
            "dev",
            local.join("NuGet").join("v3-cache"),
        );
    }
    #[cfg(windows)]
    if let Some(windir) = std::env::var_os("WINDIR") {
        let windir = PathBuf::from(windir);
        push_dir("deep-minidump", "Minidumps", "system", windir.join("Minidump"));
        push_dir(
            "deep-live-kernel",
            "Kernel reports",
            "system",
            windir.join("LiveKernelReports"),
        );
    }
    out
}

/// Whether a junk location is safe enough to select by default.
pub fn junk_is_safe(id: &str) -> bool {
    !(id.starts_with("win-update")
        || id.starts_with("cargo-")
        || id.starts_with("thumb")
        || id == "windows-old"
        || id == "prefetch"
        || id == "win-logs")
}
