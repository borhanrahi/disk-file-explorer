# PRODUCT

**Disk File Explorer** - a native file manager, disk analyzer, media hub and app uninstaller for
Windows, macOS and Linux, written entirely in Rust (GPUI-CE for the UI, no webview).

## Who it is for

People who live in a file manager all day: developers, power users and anyone who wants
WizTree-grade disk insight without giving up a beautiful, fast Explorer replacement. They are
comfortable with keyboard shortcuts, dense tables and drive letters.

## Surface mode

**Operate.** The visitor is completing a task (finding, inspecting, moving files). Scanability,
consistency, native expectations and the real usage scene outrank expression. Brand lives in
precise details: one accent, honest icons, calm surfaces.

## Truth

- Platforms: Windows, macOS, Linux. No web app.
- Stack: Rust 2024, GPUI-CE (`gpui-ce`), `windows` crate for native Windows APIs.
- License: AGPL-3.0.
- Current scope: explorer shell (tabs, navigation, list/grid, search, command palette, details).
- Roadmap: archive VFS, MFT disk analyzer, media player/quick look, deep uninstaller, shell menus.

## Design constraints (from the owner)

- No AI-slop look: no purple/pink gradients, no neon glow, no decorative glass.
- Must feel at least as polished as the Windows or macOS defaults.
- Real icon sets at generous sizes, not unicode glyphs.
- Fast, low-RAM, native. Animation is a tool, not decoration.

## Assumptions

- Light workspace first (Kestrel v3); dark theme later.
- English UI first.
- The reference the owner shared (a modern Windows file manager) is a quality bar, not a layout
  to copy.
