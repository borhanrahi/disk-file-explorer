//! Design tokens for the Kestrel v3 light workspace.
//!
//! Whisper-soft lavender neutrals, one periwinkle-indigo accent, and four
//! muted pastel category colors. Everything visual goes through this module.

// ---------------------------------------------------------------------------
// Surfaces
// ---------------------------------------------------------------------------

/// Desktop backdrop behind every panel.
pub const BG: u32 = 0xf1eef9;
/// Window chrome and sidebar.
pub const WINDOW: u32 = 0xf5f4fb;
/// Sidebar rail.
pub const PANEL: u32 = 0xf5f4fb;
/// Raised controls: inputs, pills, cards.
pub const RAISED: u32 = 0xffffff;
/// Hover state for raised controls.
pub const RAISED_HOVER: u32 = 0xe8e7f2;
/// Floating surfaces: palette, menus, main canvas.
pub const POPOVER: u32 = 0xffffff;
/// Scrim behind overlays.
pub const SCRIM: u32 = 0x1e1f264d;
/// Progress tracks and other recessed fills.
pub const TRACK: u32 = 0x1e1f2614;

// ---------------------------------------------------------------------------
// Text
// ---------------------------------------------------------------------------

pub const TEXT: u32 = 0x1e1f26;
pub const TEXT_SOFT: u32 = 0x2f3038;
pub const MUTED: u32 = 0x505262;
pub const DIM: u32 = 0x6b6d7a;
pub const FAINT: u32 = 0x8b8d9b;

// ---------------------------------------------------------------------------
// Accent
// ---------------------------------------------------------------------------

pub const ACCENT: u32 = 0x4251b8;
pub const ACCENT_SOFT: u32 = 0x3343a8;
pub const ON_ACCENT: u32 = 0xffffff;

/// The signal accent at a custom alpha, as `0xRRGGBBAA`.
pub const fn accent_alpha(alpha: u8) -> u32 {
    (ACCENT << 8) | alpha as u32
}

// ---------------------------------------------------------------------------
// Semantic file-type colors.
// Used only as icon tints on a soft wash, never as a brand gradient.
// ---------------------------------------------------------------------------

pub const AMBER: u32 = 0xa86a00;
pub const ROSE: u32 = 0xc0304a;
pub const EMERALD: u32 = 0x1f8a55;
pub const VIOLET: u32 = 0x6d4fd0;
pub const CYAN: u32 = 0x0e7c93;
pub const PINK: u32 = 0xb83a78;
pub const ORANGE: u32 = 0xb85a18;
pub const SLATE: u32 = 0x5b6478;
pub const YELLOW: u32 = 0x8a6d00;

// ---------------------------------------------------------------------------
// Overlays (0xRRGGBBAA)
// ---------------------------------------------------------------------------

pub const BORDER: u32 = 0x1e1f2621;
pub const BORDER_SOFT: u32 = 0x1e1f2614;
pub const BORDER_STRONG: u32 = 0x1e1f262e;
pub const HOVER: u32 = 0x1e1f260d;
pub const HOVER_STRONG: u32 = 0x1e1f2614;
pub const SELECTED: u32 = accent_alpha(0x1f);
pub const ACCENT_WASH: u32 = accent_alpha(0x14);

// ---------------------------------------------------------------------------
// Type scale
// ---------------------------------------------------------------------------

/// Badges, key caps, status micro-copy.
pub const FONT_TINY: f32 = 11.;
/// Metadata keys and small labels.
pub const FONT_LABEL: f32 = 12.;
/// Secondary metadata: dates, kinds, hints.
pub const FONT_META: f32 = 12.;
/// Default chrome text: tabs, breadcrumbs, controls.
pub const FONT_UI: f32 = 13.;
/// Primary content: file names, palette rows.
pub const FONT_BODY: f32 = 14.;
/// Inspector titles and card titles.
pub const FONT_TITLE: f32 = 15.;
/// Section headlines.
pub const FONT_HEADLINE: f32 = 18.;
/// The big directory title.
pub const FONT_DISPLAY: f32 = 34.;

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

pub const TAB_STRIP_H: f32 = 52.;
pub const TAB_H: f32 = 32.;
pub const ADDRESS_BAR_H: f32 = 52.;
pub const ADDRESS_FIELD_H: f32 = 36.;
pub const COMMAND_BAR_H: f32 = 48.;
pub const STATUS_BAR_H: f32 = 32.;
pub const SIDEBAR_W: f32 = 224.;
pub const DETAILS_W: f32 = 320.;
pub const ROW_H: f32 = 40.;
pub const HEADER_H: f32 = 34.;

pub const RADIUS_XS: f32 = 6.;
pub const RADIUS_SM: f32 = 8.;
pub const RADIUS_MD: f32 = 12.;
pub const RADIUS_LG: f32 = 16.;
pub const RADIUS_XL: f32 = 20.;

// ---------------------------------------------------------------------------
// Motion
// ---------------------------------------------------------------------------

pub const MOTION_FAST: u64 = 100;
pub const MOTION_BASE: u64 = 180;

// ---------------------------------------------------------------------------
// Fonts
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
pub const UI_FONT: &str = "Segoe UI Variable Text";
#[cfg(target_os = "macos")]
pub const UI_FONT: &str = "SF Pro Text";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub const UI_FONT: &str = "Inter";

#[cfg(target_os = "windows")]
pub const DISPLAY_FONT: &str = "Segoe UI Variable Display";
#[cfg(target_os = "macos")]
pub const DISPLAY_FONT: &str = "SF Pro Display";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub const DISPLAY_FONT: &str = "Inter";

#[cfg(target_os = "windows")]
pub const MONO_FONT: &str = "Cascadia Mono";
#[cfg(target_os = "macos")]
pub const MONO_FONT: &str = "SF Mono";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub const MONO_FONT: &str = "JetBrains Mono";
