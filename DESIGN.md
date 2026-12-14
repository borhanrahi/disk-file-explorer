# DESIGN

## World: Graphite Workspace

A precision desktop tool, not a marketing page. Neutral graphite surfaces, hairline borders,
one signal-blue accent, and color only where it carries meaning (file types, drive health).
Density like a code editor, hierarchy like an OS file manager.

## Tokens

Surfaces: `#08080a` app backdrop, `#0a0a0d` sidebar/details rail, `#0d0d10` window chrome,
`#141418` raised controls, `#17171c` floating surfaces. Borders are white at 4-9% opacity.
Text: `#f4f4f6` primary, `#d2d2d8` secondary, `#9b9ba5` muted, `#71717b` dim, `#4e4e57` faint.

Accent: `#5b8dff` (signal blue), soft `#a8c7ff`. Semantic file tints: amber folders, pink
images, violet video, cyan audio, orange archives, emerald code/data, rose PDF, slate
binaries - always as an icon tint on a 7% wash, never as a brand gradient.

Type scale (px): 9.5 micro (key caps, badges, status), 10.5 label (section headers, metadata
keys), 11.5 meta (dates, kinds, hints), 12.5 UI (tabs, breadcrumbs, controls), 13.5 body
(file names, palette rows), 15.5 title (inspector and empty-state headings).
Segoe UI Variable Text on Windows, SF Pro Text on macOS, Inter elsewhere; the Display cut is
used for titles. Cascadia Mono / SF Mono / JetBrains Mono for paths and numbers. Weights:
regular body, medium controls, semibold headings and active items. Tabular numerals (`tnum`)
on every date, size and count.

Geometry: 8px rhythm. Rails 248 (sidebar) and 320 (details). Rows 38, header 32, tabs 40/30,
address bar 48, command bar 44, status bar 30. Radii 12 (floating), 10 (cards), 8 (inputs,
tabs), 6 (buttons, rows), 4 (keys), full (badges). No concentric violation: inner radius =
outer − padding.

Icons: Solar (Linear), embedded as SVG, 13-18px in chrome, 26px in list badges, 38px on grid
cards, 56px in the details preview.

## Layout

Native OS titlebar, then three bands: tab strip (40), address bar (48: history, breadcrumbs,
search), command bar (44: sort, view, hidden, refresh, palette, details). Body is sidebar
(248) + file pane + details (320, collapsible with a spring). Status bar (30).

## Motion

Micro-transitions 120ms on color only; the details pane opens with a spring (`320, 24`);
the palette fades and lifts 8px over 180ms. Nothing bounces without a reason. Respect
reduced motion.

## Rules

- No gradients as brand, no glow, no glassmorphism.
- No unicode glyphs as icons.
- No nested cards, no one-sided accent bars on rounded boxes.
- Hover and selection are full-width tints with a complete border, not a side stripe.
- Every number is tabular; every control has hover, active and focus states.
