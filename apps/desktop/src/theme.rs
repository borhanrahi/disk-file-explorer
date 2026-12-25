//! Design tokens for the RustEx workspace.
//!
//! Colours are runtime values: [`apply`] swaps the whole palette (light or
//! dark, with a chosen accent) and every view reads through the accessors
//! (`theme::text()`, `theme::accent()`...). Metrics, radii and type scale stay
//! compile-time constants.
//!
//! The light palette is Kestrel v3: whisper-soft lavender neutrals, one
//! periwinkle accent and four muted pastel category colours. The dark palette
//! keeps the same identities on deep neutral surfaces with lighter tints.

use std::sync::Mutex;

/// Every colour the UI uses, as `0xRRGGBB` or `0xRRGGBBAA`.
#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: u32,
    pub window: u32,
    pub panel: u32,
    pub raised: u32,
    pub raised_hover: u32,
    pub popover: u32,
    pub scrim: u32,
    pub track: u32,
    pub text: u32,
    pub text_soft: u32,
    pub muted: u32,
    pub dim: u32,
    pub faint: u32,
    pub accent: u32,
    pub accent_soft: u32,
    pub on_accent: u32,
    pub amber: u32,
    pub rose: u32,
    pub emerald: u32,
    pub violet: u32,
    pub cyan: u32,
    pub pink: u32,
    pub orange: u32,
    pub slate: u32,
    pub yellow: u32,
    pub folder_amber: u32,
    pub on_folder_amber: u32,
    pub folder_periwinkle: u32,
    pub on_folder_periwinkle: u32,
    pub folder_rose: u32,
    pub on_folder_rose: u32,
    pub folder_mint: u32,
    pub on_folder_mint: u32,
    pub folder_lilac: u32,
    pub on_folder_lilac: u32,
    pub folder_peach: u32,
    pub on_folder_peach: u32,
    pub border: u32,
    pub border_soft: u32,
    pub border_strong: u32,
    pub hover: u32,
    pub hover_strong: u32,
    pub selected: u32,
    pub accent_wash: u32,
}

impl Palette {
    /// Recompute the values derived from the accent.
    fn with_accent(mut self, accent: u32, accent_soft: u32, on_accent: u32) -> Palette {
        self.accent = accent;
        self.accent_soft = accent_soft;
        self.on_accent = on_accent;
        self.selected = (accent << 8) | 0x1f;
        self.accent_wash = (accent << 8) | 0x14;
        self
    }
}

/// The light Kestrel palette.
const LIGHT: Palette = Palette {
    bg: 0xf1eef9,
    window: 0xf5f4fb,
    panel: 0xf5f4fb,
    raised: 0xffffff,
    raised_hover: 0xe8e7f2,
    popover: 0xffffff,
    scrim: 0x1e1f264d,
    track: 0x1e1f2614,
    text: 0x1e1f26,
    text_soft: 0x2f3038,
    muted: 0x505262,
    dim: 0x6b6d7a,
    faint: 0x8b8d9b,
    accent: 0x4251b8,
    accent_soft: 0x3343a8,
    on_accent: 0xffffff,
    amber: 0xa86a00,
    rose: 0xc0304a,
    emerald: 0x1f8a55,
    violet: 0x6d4fd0,
    cyan: 0x0e7c93,
    pink: 0xb83a78,
    orange: 0xb85a18,
    slate: 0x5b6478,
    yellow: 0x8a6d00,
    folder_amber: 0xfce7a2,
    on_folder_amber: 0x3a2e05,
    folder_periwinkle: 0xe1e6fc,
    on_folder_periwinkle: 0x1b2763,
    folder_rose: 0xfce2e6,
    on_folder_rose: 0x4a1824,
    folder_mint: 0xd5f4da,
    on_folder_mint: 0x12381c,
    folder_lilac: 0xeae3f8,
    on_folder_lilac: 0x2a1f4a,
    folder_peach: 0xffe3d4,
    on_folder_peach: 0x4a2415,
    border: 0x1e1f2621,
    border_soft: 0x1e1f2614,
    border_strong: 0x1e1f262e,
    hover: 0x1e1f260d,
    hover_strong: 0x1e1f2614,
    selected: (0x4251b8 << 8) | 0x1f,
    accent_wash: (0x4251b8 << 8) | 0x14,
};

/// The dark palette: the same lavender identity on deep neutral surfaces.
const DARK: Palette = Palette {
    bg: 0x111118,
    window: 0x16161e,
    panel: 0x16161e,
    raised: 0x22222c,
    raised_hover: 0x2d2d39,
    popover: 0x1c1c25,
    scrim: 0x08080d99,
    track: 0xffffff14,
    text: 0xf3f2f8,
    text_soft: 0xdedde8,
    muted: 0xa8a7b5,
    dim: 0x8d8c9b,
    faint: 0x747382,
    accent: 0x8b98f2,
    accent_soft: 0xacb5f8,
    on_accent: 0x14141f,
    amber: 0xe2ab4d,
    rose: 0xf27d8f,
    emerald: 0x66cc90,
    violet: 0xac90f2,
    cyan: 0x62c6d8,
    pink: 0xea85b8,
    orange: 0xe99460,
    slate: 0x9da6b8,
    yellow: 0xd6b84d,
    folder_amber: 0x3a2f14,
    on_folder_amber: 0xf1d78a,
    folder_periwinkle: 0x252a44,
    on_folder_periwinkle: 0xc3cdfb,
    folder_rose: 0x3b1f26,
    on_folder_rose: 0xf7b6c2,
    folder_mint: 0x17301f,
    on_folder_mint: 0xa9e6b6,
    folder_lilac: 0x2a2340,
    on_folder_lilac: 0xd8ccff,
    folder_peach: 0x3a2418,
    on_folder_peach: 0xf7c9a8,
    border: 0xffffff24,
    border_soft: 0xffffff14,
    border_strong: 0xffffff38,
    hover: 0xffffff0d,
    hover_strong: 0xffffff14,
    selected: (0x8b98f2 << 8) | 0x2e,
    accent_wash: (0x8b98f2 << 8) | 0x1f,
};

/// One accent choice: a name plus the three base colours each mode needs.
#[derive(Clone, Copy)]
pub struct Accent {
    pub name: &'static str,
    pub light: u32,
    pub light_soft: u32,
    pub dark: u32,
    pub dark_soft: u32,
    pub on_dark: u32,
}

pub const ACCENTS: [Accent; 6] = [
    Accent {
        name: "Periwinkle",
        light: 0x4251b8,
        light_soft: 0x3343a8,
        dark: 0x8b98f2,
        dark_soft: 0xacb5f8,
        on_dark: 0x14141f,
    },
    Accent {
        name: "Azure",
        light: 0x1d6fd1,
        light_soft: 0x155bb0,
        dark: 0x6fb1ff,
        dark_soft: 0x9cc8ff,
        on_dark: 0x0d1522,
    },
    Accent {
        name: "Violet",
        light: 0x7a3fd1,
        light_soft: 0x642fb0,
        dark: 0xb28bff,
        dark_soft: 0xc9aaff,
        on_dark: 0x170f22,
    },
    Accent {
        name: "Teal",
        light: 0x0f7d7a,
        light_soft: 0x0a6764,
        dark: 0x5fd6d0,
        dark_soft: 0x8fe6e1,
        on_dark: 0x0b1d1c,
    },
    Accent {
        name: "Rose",
        light: 0xc0306a,
        light_soft: 0xa02258,
        dark: 0xf58ab5,
        dark_soft: 0xf9b0cd,
        on_dark: 0x221016,
    },
    Accent {
        name: "Amber",
        light: 0xa8641a,
        light_soft: 0x8c5010,
        dark: 0xf0b45c,
        dark_soft: 0xf5cb8b,
        on_dark: 0x211708,
    },
];

/// The current mode and accent, for the settings page.
#[derive(Clone, Copy)]
struct Choice {
    dark: bool,
    accent: usize,
}

static CURRENT: Mutex<Palette> = Mutex::new(DARK);
static CHOICE: Mutex<Choice> = Mutex::new(Choice {
    dark: true,
    accent: 5,
});

/// The active palette, copied out (it is a handful of integers).
pub fn palette() -> Palette {
    match CURRENT.lock() {
        Ok(current) => *current,
        Err(poisoned) => *poisoned.into_inner(),
    }
}

/// Switch the whole app to a mode ("light" / "dark") and an accent name.
/// An empty mode means dark and an empty accent means Amber: the defaults
/// a fresh install starts with.
pub fn apply(mode: &str, accent: &str) {
    // Only "light" opts out of the dark default.
    let dark = !mode.eq_ignore_ascii_case("light");
    let accent = if accent.trim().is_empty() {
        "Amber"
    } else {
        accent
    };
    let index = ACCENTS
        .iter()
        .position(|item| item.name.eq_ignore_ascii_case(accent))
        .unwrap_or(5);
    let accent = ACCENTS[index];
    let base = if dark { DARK } else { LIGHT };
    let (primary, soft, on) = if dark {
        (accent.dark, accent.dark_soft, accent.on_dark)
    } else {
        (accent.light, accent.light_soft, 0xffffff)
    };
    if let Ok(mut current) = CURRENT.lock() {
        *current = base.with_accent(primary, soft, on);
    }
    if let Ok(mut choice) = CHOICE.lock() {
        *choice = Choice {
            dark,
            accent: index,
        };
    }
}

/// True when the dark palette is active.
pub fn is_dark() -> bool {
    CHOICE.lock().map(|choice| choice.dark).unwrap_or(false)
}

/// The active accent's name.
pub fn accent_name() -> &'static str {
    CHOICE
        .lock()
        .map(|choice| ACCENTS[choice.accent].name)
        .unwrap_or(ACCENTS[0].name)
}

/// The accent at a custom alpha, as `0xRRGGBBAA`.
pub fn accent_alpha(alpha: u8) -> u32 {
    (accent() << 8) | alpha as u32
}

// ---------------------------------------------------------------------------
// Colour accessors. Views call these instead of reading a constant, so a
// palette switch repaints everything.
// ---------------------------------------------------------------------------

macro_rules! colors {
    ($($name:ident),* $(,)?) => {
        $(
            pub fn $name() -> u32 {
                palette().$name
            }
        )*
    };
}

colors!(
    bg,
    window,
    panel,
    raised,
    raised_hover,
    popover,
    scrim,
    track,
    text,
    text_soft,
    muted,
    dim,
    faint,
    accent,
    accent_soft,
    on_accent,
    amber,
    rose,
    emerald,
    violet,
    cyan,
    pink,
    orange,
    slate,
    yellow,
    folder_amber,
    on_folder_amber,
    folder_periwinkle,
    on_folder_periwinkle,
    folder_rose,
    on_folder_rose,
    folder_mint,
    on_folder_mint,
    folder_lilac,
    on_folder_lilac,
    folder_peach,
    on_folder_peach,
    border,
    border_soft,
    border_strong,
    hover,
    hover_strong,
    selected,
    accent_wash,
);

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

pub const MOTION_BASE: u64 = 180;

// ---------------------------------------------------------------------------
// Fonts
// ---------------------------------------------------------------------------

pub const UI_FONT: &str = "Instrument Sans";
pub const DISPLAY_FONT: &str = "Mulish";
pub const MONO_FONT: &str = "Source Code Pro";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accents_switch_every_derived_colour() {
        apply("light", "Periwinkle");
        let light = palette();
        assert!(!is_dark());
        assert_eq!(light.accent, 0x4251b8);
        assert_eq!(accent_alpha(0x40), 0x4251b840);

        apply("dark", "Teal");
        let dark = palette();
        assert!(is_dark());
        assert_eq!(dark.accent, 0x5fd6d0);
        assert_eq!(dark.text, DARK.text);
        assert_eq!(accent_name(), "Teal");

        // Empty settings mean the default look: dark with the Amber accent.
        apply("", "");
        assert!(is_dark());
        assert_eq!(accent_name(), "Amber");

        // Back to the default for every other test in the process.
        apply("light", "Periwinkle");
    }
}
