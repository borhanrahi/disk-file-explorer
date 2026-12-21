# RustEx brand

The RustEx mark is a folder with a forward arrow knocked out of it: files, moving
forward. It is drawn on a 256 unit square and works as a solid silhouette, a gradient or
one colour.

## Colours

| Name | Hex | Use |
| --- | --- | --- |
| Lime | `#A8C93C` | Gradient start (top-left) |
| Amber | `#F0A43A` | Gradient middle |
| Ember | `#E5483A` | Gradient end (bottom-right), mono accent |
| Ink | `#111111` | One-colour mark, wordmark, body text |
| Tile | `#17181C` | App icon background |
| White | `#FFFFFF` | Reversed mark on photos and dark surfaces |

The gradient runs from top-left to bottom-right. One-colour versions use Ink (light
backgrounds) or White (dark backgrounds); the Ember mono variant is for accents only.

## Space and size

- Clear space around the mark: at least the height of the folder tab (about 15% of the
  mark's height) on every side.
- Minimum sizes: 24 px for the mark, 16 px for the app icon (it has its own tile so it
  survives the taskbar and favicon sizes).
- Do not place the gradient mark on a busy photo without the tile behind it.

## Do

- Use `rustex-symbol.svg` for the gradient mark, `rustex-app-icon.svg` for the tile.
- Use the black or white variant when only one ink is available (print, engraving, stamps).
- Keep the wordmark's cap height equal to the folder's height in a lockup (`rustex-lockup.svg`).

## Don't

- Don't rotate, skew, stretch or outline the mark.
- Don't put the gradient on a coloured background that shares its hues.
- Don't redraw the arrow as a separate element - it is a hole in the folder.

## Files

| File | What |
| --- | --- |
| `rustex-symbol.svg` | Master mark (gradient) |
| `rustex-app-icon.svg` | Tile icon used for the exe and installer |
| `rustex-lockup.svg` | Horizontal mark + wordmark |
| `rustex-wordmark.svg` | Outlined wordmark (Mulish Bold, SIL OFL) |
| `rustex.ico` | Multi-size Windows icon (16-256) |
| `variants/` | Black, white, mono, square, favicon and web/PWA icon set |
| `concepts.png` | The three concept directions that were reviewed |

The exe icon is embedded from `apps/desktop/icon.ico` through `apps/desktop/app.rc`
(build.rs, `embed-resource`), and the installer uses `rustex.ico` (`SetupIconFile`).
