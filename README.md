<p align="center">
  <img src="assets/icon.svg" width="92" alt="Disk File Explorer" />
</p>

<h1 align="center">Disk File Explorer</h1>

<p align="center">
  A fast, native file manager for Windows, macOS and Linux with a WizTree-class disk analyzer,<br />
  a junk cleaner, archive browsing, a universal media player and a deep app uninstaller.
</p>

<p align="center">
  <em>100% Rust. GPU-rendered with GPUI-CE. Coming for Windows Explorer's whole job.</em>
</p>

---

## Why

Windows Explorer is 30 years old and feels like it. This is a ground-up replacement that treats
your file system like a first-class workspace: instant navigation, real search, a disk analyzer
that actually tells you where the space went, a cleaner that knows what is safe, and
previews/playback for basically anything you throw at it.

## What's in the box

| Area | What it does | Status |
| --- | --- | --- |
| **Explorer shell** | Tabs, breadcrumbs, history, sortable virtualized list, grid with image thumbnails, search, command palette, details inspector, drives with live capacity, rename, new folder/file, multi-select, Recycle Bin, copy/cut/paste with background progress, quick look, right-click menu, terminal here | ✅ shipping |
| **Junk Cleaner** | PC Manager-class catalog (system, apps, browsers, dev caches, usage traces), Safe/Advanced ranking, recommended selection, Recycle Bin, Deep Clean with live progress and an admin-restart flow, open-app protection | ✅ shipping |
| **Disk analyzer** | NTFS `$MFT` scan with a parallel fallback, treemap, sunburst, largest files, junk presets, snapshot save/diff, on-disk scan index | 🚧 in progress |
| **Storage tools** | Drive cards, space categories, duplicate finder, large/old files, empty-folder removal, drive health (NVMe SMART unelevated, admin helper for counters) | ✅ shipping |
| **Deep uninstaller** | Installed-app inventory (registry both views, Store/AppX, Chocolatey, unregistered folders), search and filters, single and batch removal, force remove for broken entries, startup manager with On/Off, game libraries (Steam/Epic/GOG), leftover scanner with confidence scoring, and Quarantine with Restore/Delete | ✅ shipping |
| **Quick look** | Spacebar previews for images, Markdown, and text or code (first 64 KB) with syntax colours, plus type, size, modified time and path; PDF, fonts and audio/video remain | 🚧 partial |
| **Archive VFS** | Browse and extract `.zip`, `.rar`, `.7z`, `.tar`, `.iso` like folders | ⏳ planned |
| **Media engine** | Universal audio/video playback with hardware decoding, waveform scrubber, PiP | ⏳ planned |
| **Windows shell integration** | Native context menus, drag & drop, `IFileOperation`, undo history, properties | ⏳ planned |

## Stack

- **UI:** [GPUI-CE](https://gpui-ce.github.io) - GPU-accelerated, hybrid immediate/retained mode UI in pure Rust
- **Core:** Rust 2024, `windows` crate for native Windows APIs, `rayon` for parallel scans and transfers
- **Design:** Kestrel v3 - light lavender workspace, one periwinkle accent, pastel category colors (see [DESIGN.md](DESIGN.md))

## Layout

```
.
├── apps/
│   └── desktop/            # GPUI-CE desktop app
│       └── src/app/components/   # one Rust module per UI component
├── crates/
│   ├── core/               # Shared domain types (entries, drives, locations, apps, leftovers)
│   └── vfs/                # Filesystem layer (listing, drives, scan, $MFT, cache, transfers, cleanup)
├── assets/                 # Branding
├── DESIGN.md               # Kestrel v3 design system
├── STATUS.md               # What ships, what is in progress, what is pending
├── AGENTS.md               # Component rules and task flow
└── Cargo.toml              # Rust workspace
```

## Getting started

Prereqs: Rust (stable) and the platform toolchain GPUI needs - on Windows a linker
(MSVC build tools + Windows SDK, or the GNU toolchain), on macOS Xcode, on Linux the
Wayland/X11 development packages.

```sh
cargo run -p disk-file-explorer
```

Release build:

```sh
cargo build --release -p disk-file-explorer
```

## Keyboard

| Keys | Action |
| --- | --- |
| `Ctrl K` | Command palette |
| `Ctrl T` / `Ctrl W` / `Ctrl Tab` / `Ctrl 1-9` | New / close / cycle / jump to tab |
| `Ctrl L` | Edit the path |
| `Ctrl F` | Search the current folder |
| `Ctrl A` | Select all |
| `F2` / `F5` | Rename / refresh |
| `Space` | Quick look |
| `Enter` | Open |
| `Alt Left` / `Alt Right` / `Alt Up` | Back / forward / up |
| `Ctrl C` / `Ctrl X` / `Ctrl V` | Copy / cut / paste |
| `Ctrl Shift N` / `Ctrl Shift T` | New folder / terminal here |
| `Ctrl Shift J` / `Ctrl Shift U` / `Ctrl Shift D` | Junk Cleaner / Uninstaller / Disk Analyzer |
| `Delete` | Move to the Recycle Bin |

## Checks

```sh
cargo check --workspace
cargo clippy --workspace
cargo fmt --check
cargo test --workspace
```

## Roadmap

1. **Explorer shell, Junk Cleaner, Kestrel design** - shipping.
2. **Disk analyzer & storage tools** - `$MFT` scan, treemap, sunburst, snapshots, storage tools (in progress).
3. **Archive VFS** - unified `VfsNode` for folders and archives, browse and extract.
4. **Media engine & quick look** - embedded playback, waveform scrubber, PDF/font previews.
5. **Shell integration & polish** - drag & drop, `CF_HDROP` clipboard, `IFileOperation`, undo, bulk rename, default file manager.
6. **Uninstaller depth** - browser extensions, real icons, install monitor.

## License

[AGPL-3.0](LICENSE) © 2026 Borhan Uddin.
