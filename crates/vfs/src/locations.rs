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
    push(
        &mut out,
        "downloads",
        "Downloads",
        dirs::download_dir(),
        "user",
    );
    push(
        &mut out,
        "documents",
        "Documents",
        dirs::document_dir(),
        "user",
    );
    push(
        &mut out,
        "pictures",
        "Pictures",
        dirs::picture_dir(),
        "media",
    );
    push(&mut out, "music", "Music", dirs::audio_dir(), "media");
    push(&mut out, "videos", "Videos", dirs::video_dir(), "media");
    out.push(Location {
        id: "recycle".to_string(),
        label: "Recycle Bin".to_string(),
        path: crate::recycle::RECYCLE_PATH.to_string(),
        kind: "system".to_string(),
    });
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

fn push_dir(out: &mut Vec<Location>, id: &str, label: &str, kind: &str, path: PathBuf) {
    if path.exists() {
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

    push_dir(&mut out, "temp", "Temp files", "app", std::env::temp_dir());

    if let Some(local) = dirs::data_local_dir() {
        push_dir(
            &mut out,
            "d3d-cache",
            "DirectX shader cache",
            "system",
            local.join("D3DSCache"),
        );
        push_dir(
            &mut out,
            "crash-dumps",
            "Crash dumps",
            "system",
            local.join("CrashDumps"),
        );
        push_dir(
            &mut out,
            "thumb-cache",
            "Thumbnail cache",
            "system",
            local.join("Microsoft").join("Windows").join("Explorer"),
        );
        push_dir(
            &mut out,
            "win-error",
            "Windows error reports",
            "system",
            local.join("Microsoft").join("Windows").join("WER"),
        );
        push_dir(
            &mut out,
            "inet-cache",
            "Temporary Internet files",
            "system",
            local.join("Microsoft").join("Windows").join("INetCache"),
        );
        push_dir(
            &mut out,
            "nv-cache",
            "NVIDIA shader cache",
            "app",
            local.join("NVIDIA").join("DXCache"),
        );
        push_dir(
            &mut out,
            "nv-gl-cache",
            "NVIDIA GL cache",
            "app",
            local.join("NVIDIA").join("GLCache"),
        );
        push_dir(
            &mut out,
            "amd-cache",
            "AMD shader cache",
            "app",
            local.join("AMD").join("DxCache"),
        );

        push_dir(
            &mut out,
            "browser-chrome",
            "Chrome cache",
            "browser",
            local
                .join("Google")
                .join("Chrome")
                .join("User Data")
                .join("Default")
                .join("Cache"),
        );
        push_dir(
            &mut out,
            "browser-edge",
            "Edge cache",
            "browser",
            local
                .join("Microsoft")
                .join("Edge")
                .join("User Data")
                .join("Default")
                .join("Cache"),
        );
        push_dir(
            &mut out,
            "browser-brave",
            "Brave cache",
            "browser",
            local
                .join("BraveSoftware")
                .join("Brave-Browser")
                .join("User Data")
                .join("Default")
                .join("Cache"),
        );

        push_dir(
            &mut out,
            "deep-windows-caches",
            "Windows caches",
            "system",
            local.join("Microsoft").join("Windows").join("Caches"),
        );
        push_dir(
            &mut out,
            "deep-nuget",
            "NuGet cache",
            "dev",
            local.join("NuGet").join("v3-cache"),
        );
        push_dir(
            &mut out,
            "deep-steam-htmlcache",
            "Steam web cache",
            "app",
            local.join("Steam").join("htmlcache"),
        );
        push_dir(
            &mut out,
            "deep-crashpad",
            "Crashpad reports",
            "app",
            local.join("Crashpad"),
        );
        push_dir(
            &mut out,
            "deep-dx-cache",
            "DirectX pipeline cache",
            "system",
            local.join("Microsoft").join("DirectX Shader Cache"),
        );
        push_dir(
            &mut out,
            "trace-chrome-history",
            "Chrome history",
            "trace",
            local
                .join("Google")
                .join("Chrome")
                .join("User Data")
                .join("Default")
                .join("History"),
        );
        push_dir(
            &mut out,
            "trace-edge-history",
            "Edge history",
            "trace",
            local
                .join("Microsoft")
                .join("Edge")
                .join("User Data")
                .join("Default")
                .join("History"),
        );
        push_dir(
            &mut out,
            "trace-brave-history",
            "Brave history",
            "trace",
            local
                .join("BraveSoftware")
                .join("Brave-Browser")
                .join("User Data")
                .join("Default")
                .join("History"),
        );
        push_dir(
            &mut out,
            "trace-timeline",
            "Activity timeline",
            "trace",
            local.join("ConnectedDevicesPlatform"),
        );
        push_dir(
            &mut out,
            "dev-npm",
            "npm cache",
            "dev",
            local.join("npm-cache"),
        );
        push_dir(
            &mut out,
            "dev-pip",
            "pip cache",
            "dev",
            local.join("pip").join("Cache"),
        );
        push_dir(
            &mut out,
            "dev-yarn",
            "Yarn cache",
            "dev",
            local.join("Yarn").join("Cache"),
        );
        push_dir(
            &mut out,
            "dev-go",
            "Go build cache",
            "dev",
            local.join("go-build"),
        );
    }

    if let Some(roaming) = dirs::config_dir() {
        push_dir(
            &mut out,
            "vscode-cache",
            "VS Code cache",
            "dev",
            roaming.join("Code").join("Cache"),
        );
        push_dir(
            &mut out,
            "vscode-cached-data",
            "VS Code cached data",
            "dev",
            roaming.join("Code").join("CachedData"),
        );
        push_dir(
            &mut out,
            "vscode-gpu-cache",
            "VS Code GPU cache",
            "dev",
            roaming.join("Code").join("GPUCache"),
        );
        push_dir(
            &mut out,
            "discord-cache",
            "Discord cache",
            "app",
            roaming.join("discord").join("Cache"),
        );
        push_dir(
            &mut out,
            "slack-cache",
            "Slack cache",
            "app",
            roaming.join("Slack").join("Cache"),
        );
        push_dir(
            &mut out,
            "teams-cache",
            "Teams cache",
            "app",
            roaming.join("Microsoft").join("Teams").join("Cache"),
        );
        push_dir(
            &mut out,
            "recent-items",
            "Recent items",
            "system",
            roaming.join("Microsoft").join("Windows").join("Recent"),
        );
        push_dir(
            &mut out,
            "trace-jump-list",
            "Jump lists",
            "trace",
            roaming
                .join("Microsoft")
                .join("Windows")
                .join("Recent")
                .join("AutomaticDestinations"),
        );
        push_dir(
            &mut out,
            "trace-jump-list-custom",
            "Jump lists (custom)",
            "trace",
            roaming
                .join("Microsoft")
                .join("Windows")
                .join("Recent")
                .join("CustomDestinations"),
        );

        let profiles = roaming.join("Mozilla").join("Firefox").join("Profiles");
        if let Ok(entries) = std::fs::read_dir(&profiles) {
            for entry in entries.flatten() {
                push_dir(
                    &mut out,
                    "browser-firefox",
                    "Firefox cache",
                    "browser",
                    entry.path().join("cache2"),
                );
            }
        }
    }

    if let Some(home) = dirs::home_dir() {
        push_dir(
            &mut out,
            "cargo-cache",
            "Cargo registry",
            "app",
            home.join(".cargo").join("registry").join("cache"),
        );
        push_dir(
            &mut out,
            "cargo-git",
            "Cargo checkouts",
            "app",
            home.join(".cargo").join("git").join("checkouts"),
        );
        push_dir(
            &mut out,
            "dev-gradle",
            "Gradle cache",
            "dev",
            home.join(".gradle").join("caches"),
        );
    }

    #[cfg(windows)]
    if let Some(windir) = std::env::var_os("WINDIR") {
        let windir = PathBuf::from(windir);
        push_dir(
            &mut out,
            "win-temp",
            "Windows temp",
            "system",
            windir.join("Temp"),
        );
        push_dir(
            &mut out,
            "win-update",
            "Update cache",
            "system",
            windir.join("SoftwareDistribution").join("Download"),
        );
        push_dir(
            &mut out,
            "delivery-optimization",
            "Delivery Optimization files",
            "system",
            windir
                .join("SoftwareDistribution")
                .join("DeliveryOptimization"),
        );
        push_dir(
            &mut out,
            "prefetch",
            "Windows Prefetch",
            "system",
            windir.join("Prefetch"),
        );
        push_dir(
            &mut out,
            "win-logs",
            "Windows log files",
            "system",
            windir.join("Logs"),
        );
        push_dir(
            &mut out,
            "minidump",
            "System minidumps",
            "system",
            windir.join("Minidump"),
        );
        push_dir(
            &mut out,
            "live-kernel",
            "Kernel reports",
            "system",
            windir.join("LiveKernelReports"),
        );
        if let Some(system) = windir.parent() {
            push_dir(
                &mut out,
                "windows-old",
                "Windows.old",
                "system",
                system.join("Windows.old"),
            );
            push_dir(
                &mut out,
                "windows-bt",
                "Windows upgrade leftovers",
                "system",
                system.join("$WINDOWS.~BT"),
            );
            push_dir(
                &mut out,
                "windows-ws",
                "Windows upgrade downloads",
                "system",
                system.join("$Windows.~WS"),
            );
        }
    }

    if let Some(programdata) = std::env::var_os("PROGRAMDATA") {
        push_dir(
            &mut out,
            "defender-defs",
            "Defender definition leftovers",
            "system",
            PathBuf::from(programdata)
                .join("Microsoft")
                .join("Windows Defender")
                .join("Definition Updates"),
        );
    }

    out
}

/// Whether a junk location is safe enough to select by default.
pub fn junk_is_safe(id: &str) -> bool {
    !(junk_requires_admin(id)
        || id.starts_with("browser-")
        || id.starts_with("cargo-")
        || id.starts_with("deep-")
        || id.starts_with("trace-")
        || id == "recent-items")
}

/// Whether removing this location needs administrator rights.
pub fn junk_requires_admin(id: &str) -> bool {
    matches!(
        id,
        "win-update"
            | "delivery-optimization"
            | "prefetch"
            | "win-logs"
            | "minidump"
            | "live-kernel"
            | "windows-old"
            | "windows-bt"
            | "windows-ws"
            | "defender-defs"
    )
}
