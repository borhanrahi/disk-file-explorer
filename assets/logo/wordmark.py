"""Outline the RustEx wordmark from the app's Mulish variable font.

Run from the repo root:  python assets/logo/wordmark.py
Writes assets/logo/rustex-wordmark.svg (paths only, no live text).
"""

from fontTools.misc.transform import Transform
from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

FONT = "apps/desktop/assets/fonts/Mulish.ttf"
TEXT = "RustEx"
WEIGHT = 700
SCALE = 0.1  # font units to SVG units

font = instantiateVariableFont(TTFont(FONT), {"wght": WEIGHT})
glyphs = font.getGlyphSet()
cmap = font.getBestCmap()
metrics = font["hmtx"]

parts = []
x = 0.0
min_x, min_y, max_x, max_y = 1e9, 1e9, -1e9, -1e9
for character in TEXT:
    name = cmap[ord(character)]
    pen = SVGPathPen(glyphs)
    transform = Transform(SCALE, 0, 0, -SCALE, x, 0)
    glyphs[name].draw(TransformPen(pen, transform))
    commands = pen.getCommands()
    if commands:
        parts.append(commands)
    bounds = BoundsPen(glyphs)
    glyphs[name].draw(TransformPen(bounds, transform))
    if bounds.bounds:
        x0, y0, x1, y1 = bounds.bounds
        min_x, min_y = min(min_x, x0), min(min_y, y0)
        max_x, max_y = max(max_x, x1), max(max_y, y1)
    x += metrics[name][0] * SCALE

width = max_x - min_x
height = max_y - min_y
svg = (
    '<svg xmlns="http://www.w3.org/2000/svg" '
    f'viewBox="{min_x:.2f} {min_y:.2f} {width:.2f} {height:.2f}" '
    f'width="{width:.0f}" height="{height:.0f}">\n'
    "  <title>RustEx wordmark</title>\n"
    f'  <path fill="#111111" d="{" ".join(parts)}"/>\n'
    "</svg>\n"
)
with open("assets/logo/rustex-wordmark.svg", "w", encoding="utf-8") as handle:
    handle.write(svg)
print(f"wrote assets/logo/rustex-wordmark.svg  {width:.1f}x{height:.1f}")

# Horizontal lockup: folder mark, gap, wordmark, all centred on one line.
FOLDER = (
    "M44 176 V80 A12 12 0 0 1 56 68 H104 L124 88 H200 A12 12 0 0 1 212 100 "
    "V176 A12 12 0 0 1 200 188 H56 A12 12 0 0 1 44 176 Z "
    "M96 134 H148 V112 L184 148 L148 184 V156 H96 Z"
)
HEIGHT = 120.0
mark_scale = 110.0 / 168.0
mark_h = 120.0 * mark_scale
mark_x = -44.0 * mark_scale
mark_y = (HEIGHT - mark_h) / 2.0 - 68.0 * mark_scale
word_scale = 60.0 / height
word_x = 138.0 - min_x * word_scale
word_y = (HEIGHT - height * word_scale) / 2.0 - min_y * word_scale
lockup_width = 138.0 + width * word_scale
lockup = (
    '<svg xmlns="http://www.w3.org/2000/svg" '
    f'viewBox="0 0 {lockup_width:.0f} {HEIGHT:.0f}" '
    f'width="{lockup_width:.0f}" height="{HEIGHT:.0f}">\n'
    "  <title>RustEx lockup</title>\n"
    "  <defs>\n"
    '    <linearGradient id="warm" x1="0" y1="0" x2="1" y2="1">\n'
    '      <stop offset="0" stop-color="#A8C93C"/>\n'
    '      <stop offset="0.45" stop-color="#F0A43A"/>\n'
    '      <stop offset="1" stop-color="#E5483A"/>\n'
    "    </linearGradient>\n"
    "  </defs>\n"
    f'  <g transform="translate({mark_x:.2f} {mark_y:.2f}) scale({mark_scale:.4f})">\n'
    f'    <path fill="url(#warm)" fill-rule="evenodd" d="{FOLDER}"/>\n'
    "  </g>\n"
    f'  <g transform="translate({word_x:.2f} {word_y:.2f}) scale({word_scale:.4f})">\n'
    f'    <path fill="#111111" d="{" ".join(parts)}"/>\n'
    "  </g>\n"
    "</svg>\n"
)
with open("assets/logo/rustex-lockup.svg", "w", encoding="utf-8") as handle:
    handle.write(lockup)
print(f"wrote assets/logo/rustex-lockup.svg  {lockup_width:.0f}x{HEIGHT:.0f}")
