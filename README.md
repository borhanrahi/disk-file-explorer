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

***


## Why

Windows Explorer is 30 years old and feels like it. This is a ground-up replacement that treats
your file system like a first-class workspace: instant navigation, real search, a disk analyzer
that actually tells you where the space went, a cleaner that knows what is safe, and
previews/playback for basically anything you throw at it.

## What's in the box

| Area                                  | What it does                                                                                                                                                                                                                                                                                                                                                                                                                                               | Status          |
| ------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------- |
| **Explorer shell**                    | Tabs, breadcrumbs, history, sortable virtualized list, grid with image thumbnails, search, command palette, details inspector, drives with live capacity, rename, new folder/file, multi-select, Recycle Bin, copy/cut/paste with background progress, quick look, right-click menu, terminal here, hover tooltips on icon controls                                                                                                                        | ✅ shipped       |
| **Tabs, panes and views**             | Tab drag-out into a window, pinned/named tabs, saved sessions (auto-restored plus named), dual pane + pane compare, responsive layout on narrow windows (compact toolbars, dense columns, fitting modals), Details/Grid/List/Columns/Photos views, grouping, per-folder layout memory, right-side preview pane, colour tags, Shelf                                                                                                                         | ✅ shipped       |
| **Remote locations**                  | Network shares (hosts and shares discovered, UNC folders browsed), FTP and SFTP (browse, preview, open, new folder, rename, delete, upload, password and host-key prompts, remembered servers)                                                                                                                                                                                                                                                             | ✅ shipped       |
| **Files, next**                       | Shipped: fast Win32 folder listing (`FindFirstFileExW` with large fetch), streamed listing batches with cancel-on-navigate, bulk rename with tokens and swap-safe planning, undo/redo of file batches (`Ctrl Z` / `Ctrl Y`), parallel `CopyFile2` copies with restartable partials, size verification and a crash-safe resume journal, the paste conflict prompt (replace/skip/keep both), fast Recycle Bin (`$R`/`$I` records), folder sizes on demand, Send to, opt-in Explorer context-menu entries, drag & drop from Explorer/desktop into the window, and the native Explorer menu (`Show more options…` / `Shift F10`). Still planned: dragging out to other apps; Windows has no supported way to make a third-party app the default file manager | 🚧 in progress  |
| **Junk Cleaner**                      | PC Manager-class catalog (system, apps, browsers, dev caches, usage traces), Safe/Advanced ranking, recommended selection, Recycle Bin, Deep Clean with live progress and an admin-restart flow, open-app protection                                                                                                                                                                                                                                       | ✅ shipping      |
| **Disk analyzer**                     | NTFS `$MFT` scan with a parallel fallback, treemap, sunburst, largest files, junk presets, snapshot save/diff, on-disk scan index                                                                                                                                                                                                                                                                                                                          | 🚧 in progress  |
| **Storage tools**                     | Drive cards, space categories, duplicate finder, large/old files, empty-folder removal, drive health (NVMe SMART unelevated, admin helper for counters)                                                                                                                                                                                                                                                                                                    | ✅ shipping      |
| **Deep uninstaller**                  | Installed-app inventory (registry both views, Store/AppX, Chocolatey, unregistered folders), search and filters, single and batch removal, force remove for broken entries, startup manager with On/Off, game libraries (Steam/Epic/GOG), leftover scanner with confidence scoring, and Quarantine with Restore/Delete                                                                                                                                     | ✅ shipping      |
| **Quick look**                        | Spacebar previews for images, Markdown, text or code (first 64 KB with syntax colours), PDF pages (arrow keys turn pages), fonts, and audio/video cover art or first frame, plus type, size, modified time and path; playback and extended viewers come with the media engine                                                                                                                                                                              | ✅ shipping      |
| **Archive VFS**                       | Browse and extract `.zip`, `.rar`, `.7z`, `.tar`, `.tar.gz`/`.tgz`, `.iso` like folders; create ZIP/7z/tar.zst and edit inside archives planned                                                                                                                                                                                                                                                                                                            | ✅ shipped       |
| **Media engine**                      | Universal audio/video playback with hardware decoding, waveform scrubber, PiP, DirectLook-style helper process, extended preview viewers (archive, CSV, email, hex, info, RTL Markdown, zoom/compare, documents), bottom preview position, thumbnail cache                                                                                                                                                                                                 | ✅ shipping (v1) |
| **Search**                            | Name index per drive (NTFS `$MFT` when the volume is readable, parallel folder walk otherwise, persisted under the app data dir) and quick search (`Alt+Space` system-wide, `Ctrl+Shift+F` in app) across apps, files, folders, bookmarks, Windows settings and arithmetic; recency and learned-pick ranking; incremental USN deltas still planned                                                                                                         | ✅ shipping (v1) |
| **Organizer and Convert**             | Rules-based organizer (conditions on name/extension/kind/size/age; move, folder or rename templates, Recycle Bin; preview + undo) and Convert for pictures, tables, documents, archives and media (audio/video need ffmpeg), from the right-click menu, palette and CLI                                                                                                                                                                                    | ✅ shipping (v1) |
| **Properties and columns**            | Own tabbed Properties sheet (General, Shortcut, Compatibility, Security, Details, Digital signatures, Sharing, Customize, Hashes; Alt+Enter or right-click) and configurable Details columns (modified, created, accessed, type, size, extension, path) with sort and grouping                                                                                                                                                                                | ✅ shipped       |
| **Themes and workspace** (planned)    | Theme folders + icon themes, toolbar layout editor, keymap editor, speed test, folder tree and bookmarks bar, quick commands/aliases/address commands, open-with rules, background/tray resident mode and fast start (the weekly GitHub update check ships)                                                                                                                                                                                                  | ⏳ planned       |
| **Uninstaller second pass** (planned) | Browser extensions, other-account apps, real icons, install dates, running detection, install monitoring and trace export/import, scheduled-task leftovers, digital signatures, hidden programs, uninstall history, Windows optional features/updates                                                                                                                                                                                                      | ⏳ planned       |
| **Extras and localization** (planned) | Junk-files pattern scan, cookies to preserve, delete locked files on reboot, delete-now/shred modes, scheduled clean, tray quick clean, start with Windows, low-disk warning, CLI, Windows tools, size units, Hunter, backup manager/restore point, startup polish, system health score, localization (the opt-in Explorer menu ships)                                                                                                                         | ⏳ planned       |
| **Windows shell integration**         | Shipped: the native Explorer context menu behind "Show more options…" (also `Shift F10`), drop files from Explorer/desktop/browsers into the window, opt-in "Open in Disk File Explorer" menu entries, own right-click menu and tabbed Properties sheet. Planned: drag out, `IFileOperation`, undo history                                                                                                                                                         | 🚧 in progress  |
| **Nearby Send**                       | Send files and folders to the same app on other computers in the local network, AirDrop-style: mDNS discovery, encrypted QUIC (TLS 1.3), pairing with a six-digit code, resumable verified transfers, cross-platform (Windows, macOS, Linux)                                                                                                                                                                                                               | ✅ shipped       |
| **Optional ecosystem** (later)        | Window switcher, screen snip + OCR, Dock/Start/taskbar/desktop shell experiments with guard, jump lists, HyperIsland/widgets, add-ons store/download manager, control centre toggles                                                                                                                                                                                                                                                                       | 🔬 research     |

Speed work: the batched Win32 folder listing and the parallel `CopyFile2` copy engine
(restartable partials, size verification) have landed, along with the fast Recycle Bin
reader. Remaining: per-disk copy tuning, a crash-safe journal with a resume/conflict UI and
read-ahead handover. The design
notes and slice plan come from an MIT-licensed reference file manager; see
[UPGRADE\_PLAN.md](UPGRADE_PLAN.md) sections 9-14 for how its fast open and fast copy work and the
second-pass feature inventory.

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
││   ├── vfs/                # Filesystem layer (listing, drives, scan, $MFT, cache, transfers, cleanup)
│   └── nearby/             # Nearby Send: mDNS discovery, QUIC/TLS 1.3, pairing, transfers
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

| Keys                                             | Action                                       |
| ------------------------------------------------ | -------------------------------------------- |
| `Ctrl K`                                         | Command palette                              |
| `Ctrl T` / `Ctrl W` / `Ctrl Tab` / `Ctrl 1-9`    | New / close / cycle / jump to tab            |
| `Ctrl L`                                         | Edit the path                                |
| `Ctrl F`                                         | Search the current folder                    |
| `Ctrl A`                                         | Select all                                   |
| `F2` / `F5`                                      | Rename / refresh                             |
| `Space`                                          | Quick look                                   |
| `Enter`                                          | Open                                         |
| `Alt Left` / `Alt Right` / `Alt Up`              | Back / forward / up                          |
| `Ctrl C` / `Ctrl X` / `Ctrl V`                   | Copy / cut / paste                           |
| `Ctrl Shift N` / `Ctrl Shift T`                  | New folder / terminal here                   |
| `Ctrl Shift J` / `Ctrl Shift U` / `Ctrl Shift D` | Junk Cleaner / Uninstaller / Disk Analyzer   |
| `Ctrl Shift F` / `Alt Space`                     | Quick search (Alt+Space works system-wide)   |
| `Page Up` / `Page Down`                          | Previous / next page of quick search results |
| `Ctrl Shift B` / `Ctrl Shift E`                  | Dual pane / preview pane                     |
| `Ctrl Shift S` / `Ctrl Shift O`                  | Saved sessions / open folder in a new window |
| `Ctrl Shift A`                                   | Add selection to the Shelf                   |
| `Delete`                                         | Move to the Recycle Bin                      |

## Checks

```sh
cargo check --workspace
cargo clippy --workspace
cargo fmt --check
cargo test --workspace
```

## Roadmap

1. **Explorer shell, Junk Cleaner, Kestrel design** - shipping.
2. **Disk analyzer & storage tools** - `$MFT` scan, treemap, sunburst, snapshots, storage tools (in progress); remaining: alternate data streams, sparse/compressed flags, exclusions honored/reported, byte-budget folding, live progress tree, JSON export, incremental USN index, atomic SWR cache (Steps 7, 11).
3. **Fast listing and copy engine** - batched Win32 listing, parallel `CopyFile2` with restartable/verified copies, crash-safe journal + resume, conflict prompt, fast Recycle Bin (shipping); remaining: disk-kind tuning and read-ahead (Steps 13-14).
4. **Tabs, panes, views and preview** - drag-out windows, saved sessions, dual pane, folder compare, Details/Grid/List/Columns/Photos, grouping, layouts, preview pane, colour tags, Shelf (shipping); polish: multi-column sort, auto columns, justified Photos, per-tab splits, off-UI preview loads, bottom preview, extended viewers (Steps 17-19, 26).
5. **Files and shell** - undo/redo, bulk rename, folder sizes on demand, Properties sheet and property columns, Send to, drop-in from Explorer, Explorer menu registration, native Explorer menu (shipping); remaining: drag out, `IFileOperation`, hash/diff/log/Git column (Steps 14-16, 20-21, 28-30).
6. **Remote locations** - network shares, FTP and SFTP (shipping); polish: tag sorting/`desktop.ini` tags, OpenSSH agent SFTP, WinINet FTP proxy, live host validation (Step 19).
7. **Archive VFS** - browse and extract zip, rar, 7z, tar, tar.gz and iso (shipping); create ZIP/7z/tar.zst, edit inside archives, password-protected reads (Step 27).
8. **Nearby Send** - cross-platform nearby-device transfer (mDNS, QUIC/TLS 1.3, pairing, resumable verified sends) (shipping, Step 22).
9. **Search, organizer and convert** - name index + quick search ship (Step 23 v1: MFT build, persisted index, watcher invalidation, quick search panel); remaining: incremental USN deltas, web fallback, global hotkey while resident. The rules-based organizer and Convert menu ship (Steps 24-25).
10. **Media engine & quick look** - embedded playback, waveform scrubber, PiP, DirectLook-style preview helper, extended viewers, thumbnail cache (Step 26).
11. **Themes, workspace and background** - theme folders/icon themes, toolbar layout and keymap editors, speed test, folder tree, bookmarks bar, quick commands/aliases/address commands, open-with rules, background/tray resident mode, fast start; the weekly update check ships (Steps 31-33).
12. **Uninstaller depth** - browser extensions, other-account apps, real icons, install dates, running detection, install monitoring/traces, scheduled-task leftovers, digital signatures, hidden programs, uninstall history, Windows optional features/updates (Steps 1-5, 36).
13. **Extras and localization** - junk-files pattern scan, cookies to preserve, delete on reboot, delete-now/shred modes, scheduled clean, tray quick clean, start with Windows, low-disk warning, CLI, Windows tools, size units, Hunter, backups/restore point, startup polish, system health score, i18n (Steps 34, 36).
14. **Optional ecosystem** - window switcher, screen snip + OCR, Dock/desktop shell experiments, jump lists, HyperIsland/widgets, add-ons store/download manager (Step 35, later).

## License

[AGPL-3.0](LICENSE) © 2026 Borhan Uddin.
