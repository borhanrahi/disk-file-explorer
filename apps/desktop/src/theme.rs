//! Design tokens: graphite surfaces, one signal accent, semantic file colors.
//!
//! Every visual decision goes through this module so the app keeps one voice:
//! a surface ladder from `BG` to `POPOVER`, a text ladder from `TEXT` to
//! `FAINT`, a single blue accent, and a compact type scale tuned for dense
//! desktop UI.

// ---------------------------------------------------------------------------
// Surfaces
// ---------------------------------------------------------------------------

/// App backdrop behind every panel.
pub const BG: u32 = 0x08080a;
/// Window chrome: tab strip, address bar, command bar.
pub const WINDOW: u32 = 0x0d0d10;
/// Sidebar and details rail.
pub const PANEL: u32 = 0x0a0a0d;
/// Raised controls: inputs, pills, cards.
pub const RAISED: u32 = 0x141418;
/// Hover state for raised controls.
pub const RAISED_HOVER: u32 = 0x1a1a20;
/// Floating surfaces: palette, menus.
pub const POPOVER: u32 = 0x17171c;
/// Scrim behind the command palette.
pub const SCRIM: u32 = 0x00000066;

// ---------------------------------------------------------------------------
// Text
// ---------------------------------------------------------------------------

pub const TEXT: u32 = 0xf4f4f6;
pub const TEXT_SOFT: u32 = 0xdcdce2;
pub const MUTED: u32 = 0xb4b4be;
pub const DIM: u32 = 0x8e8e99;
pub const FAINT: u32 = 0x6c6c77;

// ---------------------------------------------------------------------------
// Accent
// ---------------------------------------------------------------------------

pub const ACCENT: u32 = 0x5b8dff;
pub const ACCENT_SOFT: u32 = 0xa8c7ff;
pub const ON_ACCENT: u32 = 0xffffff;

/// The signal accent at a custom alpha, as `0xRRGGBBAA`.
pub const fn accent_alpha(alpha: u8) -> u32 {
    (ACCENT << 8) | alpha as u32
}

// ---------------------------------------------------------------------------
// Semantic file-type colors.
// Used only as icon tints, never as a brand gradient.
// ---------------------------------------------------------------------------

pub const AMBER: u32 = 0xe8b04b;
pub const ROSE: u32 = 0xe8838b;
pub const EMERALD: u32 = 0x4fc98f;
pub const VIOLET: u32 = 0x9c8cf5;
pub const CYAN: u32 = 0x53c4d8;
pub const PINK: u32 = 0xe58fb6;
pub const ORANGE: u32 = 0xe79a63;
pub const SLATE: u32 = 0x8d97ab;
pub const YELLOW: u32 = 0xd6bf55;

// ---------------------------------------------------------------------------
// Overlays (0xRRGGBBAA)
// ---------------------------------------------------------------------------

pub const BORDER: u32 = 0xffffff1f;
pub const BORDER_SOFT: u32 = 0xffffff12;
pub const BORDER_STRONG: u32 = 0xffffff2e;
pub const HOVER: u32 = 0xffffff0d;
pub const HOVER_STRONG: u32 = 0xffffff1a;
pub const SELECTED: u32 = accent_alpha(0x24);
pub const ACCENT_WASH: u32 = accent_alpha(0x16);

// ---------------------------------------------------------------------------
// Type scale
// ---------------------------------------------------------------------------

/// Badges, key caps, status micro-copy.
pub const FONT_TINY: f32 = 11.;
/// Section labels and metadata keys.
pub const FONT_LABEL: f32 = 12.;
/// Secondary metadata: dates, kinds, hints.
pub const FONT_META: f32 = 13.;
/// Default chrome text: tabs, breadcrumbs, controls.
pub const FONT_UI: f32 = 13.;
/// Primary content: file names, palette rows.
pub const FONT_BODY: f32 = 14.;
/// Inspector titles and empty-state headings.
pub const FONT_TITLE: f32 = 16.;
/// Folder headlines above a view.
pub const FONT_HEADLINE: f32 = 24.;
/// Big numbers and hero moments.
pub const FONT_DISPLAY: f32 = 32.;

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

pub const TAB_STRIP_H: f32 = 44.;
pub const TAB_H: f32 = 32.;
pub const ADDRESS_BAR_H: f32 = 52.;
pub const ADDRESS_FIELD_H: f32 = 36.;
pub const COMMAND_BAR_H: f32 = 48.;
pub const STATUS_BAR_H: f32 = 32.;
pub const SIDEBAR_W: f32 = 248.;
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

pub const MOTION_FAST: u64 = 120;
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
