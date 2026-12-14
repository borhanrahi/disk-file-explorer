//! Design tokens: neutral graphite surfaces, one signal accent, semantic file colors.

pub const BG: u32 = 0x0a0a0d;
pub const WINDOW: u32 = 0x101014;
pub const PANEL: u32 = 0x0e0e12;

pub const TEXT: u32 = 0xf4f4f5;
pub const TEXT_SOFT: u32 = 0xd4d4d8;
pub const MUTED: u32 = 0x9b9ba3;
pub const DIM: u32 = 0x71717a;
pub const FAINT: u32 = 0x52525b;

pub const ACCENT: u32 = 0x4f8cff;
pub const ACCENT_SOFT: u32 = 0x9cc2ff;

// Semantic file-type colors. Used only as icon tints, never as a brand gradient.
pub const AMBER: u32 = 0xf2b544;
pub const ROSE: u32 = 0xf47c7c;
pub const EMERALD: u32 = 0x46c98a;
pub const VIOLET: u32 = 0x9d8cff;
pub const CYAN: u32 = 0x4cc9dd;
pub const PINK: u32 = 0xe989b8;
pub const ORANGE: u32 = 0xe99a5c;
pub const SLATE: u32 = 0x8f9bb3;
pub const YELLOW: u32 = 0xd9c04f;

// Alpha overlays (0xRRGGBBAA).
pub const BORDER: u32 = 0xffffff14;
pub const BORDER_SOFT: u32 = 0xffffff0a;
pub const HOVER: u32 = 0xffffff08;
pub const SELECTED: u32 = 0x4f8cff1f;
pub const ACCENT_WASH: u32 = 0x4f8cff14;

#[cfg(target_os = "windows")]
pub const UI_FONT: &str = "Segoe UI Variable Text";
#[cfg(target_os = "macos")]
pub const UI_FONT: &str = "SF Pro Text";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub const UI_FONT: &str = "Inter";

#[cfg(target_os = "windows")]
pub const MONO_FONT: &str = "Cascadia Mono";
#[cfg(target_os = "macos")]
pub const MONO_FONT: &str = "SF Mono";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub const MONO_FONT: &str = "JetBrains Mono";
