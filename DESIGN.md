# DESIGN

## World: Graphite Workspace

A precision desktop tool, not a marketing page. Neutral graphite surfaces, hairline borders,
one signal-blue accent, and color only where it carries meaning (file types, drive health).
Density like a code editor, hierarchy like an OS file manager.

## Tokens

Surface ladder: `#0a0a0d` app, `#0e0e12` panels, `#101014` windows, `#141419` raised,
`#1a1a21` popovers. Borders are white at 4-8% opacity. Text: `#f4f4f5` primary, `#d4d4d8`
secondary, `#9b9ba3` muted, `#71717a` dim, `#52525b` faint.

Accent: `#4f8cff` (signal blue), soft `#9cc2ff`. Semantic file tints: amber folders, pink
images, violet video, cyan audio, orange archives, emerald code/data, rose PDF, slate
binaries - always as an icon tint on a 7% wash, never as a brand gradient.

Type: Segoe UI Variable Text on Windows, SF Pro Text on macOS, Inter elsewhere; Cascadia Mono /
SF Mono / JetBrains Mono for paths and numbers. Scale 12 / 11.5 / 11 / 10.5 / 10 / 9.5 / 9.
Weights: regular body, medium controls, semibold headings and active items. Tabular numerals
(`tnum`) on every date, size and count.

Geometry: 8px rhythm. Radii 10 (panels), 8 (inputs, tabs), 7 (buttons, rows), 6 (menu rows),
4 (keys), full (badges). No concentric violation: inner radius = outer − padding.

Icons: Lucide, embedded as SVG, 16-18px in chrome, 26px in list badges, 40px in grid,
54px in the details preview.

## Layout

Native OS titlebar, then three bands: tab strip (36), address bar (44: history, breadcrumbs,
search), command bar (38: sort, view, hidden, refresh, palette, details). Body is sidebar
(240) + file pane + details (300, collapsible with a spring). Status bar (28).

## Motion

Micro-transitions 120-150ms on color only; the details pane opens with a spring (`320, 24`);
the palette fades and lifts 8px. Nothing bounces without a reason. Respect reduced motion.

## Rules

- No gradients as brand, no glow, no glassmorphism.
- No unicode glyphs as icons.
- No nested cards, no one-sided accent bars on rounded boxes.
- Hover and selection are full-width tints with a complete border, not a side stripe.
- Every number is tabular; every control has hover, active and focus states.
