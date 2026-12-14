# DESIGN

## World: Kestrel v3

A 100% Rust, cross-platform desktop suite on GPUI-CE: file manager, `$MFT` disk
analyzer, archive VFS, media engine, quick look and deep uninstaller. The v3 shell is
an uncluttered two-column workspace - a soft lavender sidebar and a wide white canvas -
finished with a floating bottom dock.

## Surfaces

Whisper-soft lavender neutrals carry the hierarchy; heavy borders do not.

- Backdrop `#F1EEF9`, window/sidebar `#F5F4FB`, main canvas `#FFFFFF`.
- Controls `#FFFFFF`, hover `#E8E7F2`, recessed tracks at 8% ink.
- Text `#1E1F26` primary, `#2F3038` secondary, `#505262` muted, `#6B6D7A` dim,
  `#8B8D9B` faint.
- Accent `#4251B8` (periwinkle-indigo), on-accent white, container `#E4E8FF`.
- Category pastels: folder amber `#FCE7A2`, periwinkle `#E1E6FC`, rose `#FCE2E6`,
  mint `#D5F4DA`, each with a dark on-color for text and glyphs.

## Type

| Token | px | Use |
| --- | --- | --- |
| display | 34 | Directory title |
| headline | 18 | Section headings |
| title | 15 | Card and inspector titles |
| body | 14 | File names, palette rows |
| ui | 13 | Tabs, breadcrumbs, controls |
| meta | 12 | Dates, kinds, hints |
| tiny | 11 | Badges, key caps, status |

Instrument Sans for interface text, Mulish for display headings, Source Code Pro for
paths, sizes and `$MFT` values (falling back to Segoe UI Variable on Windows until the
fonts are embedded). Tabular numerals on every count, date and byte size.

## Geometry

Spacing follows a 4 px rhythm with 8/12/16/24 gutters. Radii: 8 controls, 12 rows and
inputs, 16 cards, 20 canvas, full for pills, tabs, chips and dock buttons. The sidebar is
224 px; rows 40 px; the chrome bands are 52/52/48, closed by a floating dock.

## Icons

Solar Icon Set (Linear), embedded as SVG masks and tinted by text color. 13-18 px in
chrome, 26 px in list badges, 38 px on cards. Never unicode glyphs as icons.

## Motion

100 ms ease-out for hover and press, 180 ms cubic-bezier(0.2, 0, 0, 1) for surfaces.
The inspector springs open; the palette lifts 8 px and fades. Respect reduced motion.

## Rules

- No gradients as brand, no glow, no glassmorphism.
- No nested cards and no one-sided accent bars on rounded boxes.
- Hover and selection are full-width tints with a complete border, never a side stripe.
- Every control has hover, active and focus states; every number is tabular.
- Pastel colors are category signals (folder amber, disk amber, media rose, builds
  mint), not decoration.
