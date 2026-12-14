<p align="center">
  <img src="assets/icon.svg" width="92" alt="Disk File Explorer" />
</p>

<h1 align="center">Disk File Explorer</h1>

<p align="center">
  A fast, native file manager for Windows, macOS and Linux with a WizTree-class disk analyzer,<br />
  archive browsing, a universal media player and a deep app uninstaller.
</p>

<p align="center">
  <em>100% Rust. GPU-rendered with GPUI. Coming for Windows Explorer's whole job.</em>
</p>

---

## Why

Windows Explorer is 30 years old and feels like it. This is a ground-up replacement that treats
your file system like a first-class workspace: instant navigation, real search, a disk analyzer
that actually tells you where the space went, and previews/playback for basically anything you
throw at it.

## What's in the box

| Area | What it does | Status |
| --- | --- | --- |
| **Explorer shell** | Tabs, breadcrumbs, history, sortable virtualized list, grid view, search, command palette, details inspector, drives with live capacity, rename, new folder, Recycle Bin, copy/cut/paste, quick look, right-click menu, terminal here | ✅ shipping (native GPUI) |
| **Disk analyzer** | Recursive folder scan, space breakdown, largest items (NTFS `$MFT`, treemap, sunburst, snapshots next) | 🚧 in progress |
| **Archive VFS** | Browse `.zip`, `.rar`, `.7z`, `.tar`, `.iso` like folders without extracting | 🚧 |
| **Media engine** | Universal audio/video playback with hardware decoding, waveform scrubber, PiP | 🚧 |
| **Quick look** | Spacebar previews for images, code, Markdown, PDF, fonts and media | 🚧 |
| **Deep uninstaller** | Installed-app inventory, leftover scanner with confidence scoring, batch removal | 🚧 |
| **Windows shell integration** | Native context menus, drag & drop, `IFileOperation`, undo history, properties | 🚧 |

## Stack

- **UI:** [GPUI-CE](https://gpui-ce.github.io) - GPU-accelerated, hybrid immediate/retained mode UI in pure Rust
- **Core:** Rust 2024, `windows` crate for native Windows APIs, `rayon`/`tokio` for the heavy lifting
- **Design:** neutral dark surfaces, one signal accent, spring-driven transitions

## Layout

```
.
├── apps/
│   └── desktop/            # GPUI-CE desktop app
├── crates/
│   ├── core/               # Shared domain types (entries, drives, locations)
│   └── vfs/                # Virtual file system layer (local today, archives next)
├── assets/                 # Branding
├── Cargo.toml              # Rust workspace
└── docs/                   # Local design notes (not tracked)
```

## Getting started

Prereqs: Rust (stable) and the platform toolchain GPUI needs - on Windows the MSVC build tools
and Windows SDK; on macOS Xcode; on Linux the Wayland/X11 development packages.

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
| `Ctrl T` / `Ctrl W` / `Ctrl Tab` | New / close / cycle tabs |
| `Ctrl L` | Edit the path |
| `Ctrl F` | Search the current folder |
| `F2` / `F5` | Rename / refresh |
| `Space` | Quick look |
| `Enter` | Open |
| `Alt Left` / `Alt Right` / `Alt Up` | Back / forward / up |
| `Ctrl C` / `Ctrl X` / `Ctrl V` | Copy / cut / paste |
| `Ctrl Shift N` / `Ctrl Shift T` | New folder / terminal here |
| `Delete` | Move to the Recycle Bin |

## Checks

```sh
cargo check --workspace
cargo clippy --workspace
cargo fmt --check
cargo test --workspace
```

## Roadmap

1. **Core explorer & archive VFS** - native GPUI shell, virtualized table, command palette, unified `VfsNode` for folders and archives.
2. **Native shell & media engine** - COM STA thread for context menus and file operations, embedded `libmpv` for playback and quick look.
3. **WizTree engine & GPU visualizations** - raw NTFS `$MFT` parsing, USN journal watcher, treemap and sunburst.
4. **Deep uninstaller & polish** - Win32/AppX inventory, leftover scanner, bulk rename, "set as default file manager".

## License

[AGPL-3.0](LICENSE) © 2026 Borhan Uddin.
