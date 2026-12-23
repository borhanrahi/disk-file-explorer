[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/rustex/) [![As seen on Open Source Alternatives](https://www.opensourcealternatives.to/badge-osa.svg)](https://www.opensourcealternatives.to)

<p align="center">
  <img src="assets/logo/rustex-app-icon.svg" width="104" alt="RustEx logo" />
</p>

<h1 align="center">RustEx</h1>

<p align="center">
  <strong>The file manager Windows should have shipped.</strong><br />
  A 100% Rust file manager and NTFS <code>$MFT</code> disk analyzer - a WizTree + Windows Explorer alternative, GPU-rendered with GPUI-CE.
</p>

<p align="center">
  <img src="assets/screenshots/explorer.png" width="820" alt="Browsing a folder in RustEx" />
</p>

<p align="center">
  <img src="assets/screenshots/disk-analyzer.png" width="404" alt="Disk Analyzer on a project folder" />
  <img src="assets/screenshots/junk-cleaner.png" width="404" alt="Junk Cleaner scanning" />
</p>

<p align="center">
  <img src="assets/screenshots/dashboard.png" width="820" alt="The RustEx dashboard with the system health score" />
</p>

<p align="center"><sub>Light mode - same pages, switchable any time from the top bar or Settings</sub></p>

<p align="center">
  <img src="assets/screenshots/explorer-light.png" width="270" alt="RustEx in light mode" />
  <img src="assets/screenshots/disk-analyzer-light.png" width="270" alt="Disk Analyzer in light mode" />
  <img src="assets/screenshots/dashboard-light.png" width="270" alt="Dashboard in light mode" />
</p>

***

## What is RustEx?

RustEx is a file manager first: tabs, panes, previews, search and every file operation you
expect, done natively and quickly. It is a Windows Explorer replacement that also folds in
the tools you normally install separately - a WizTree-style disk analyzer that reads the NTFS
`$MFT` directly, a junk cleaner, an uninstaller, an archive browser, a media player and more -
all working on the same selection, in the same window.

It is 100% Rust and draws its whole interface with GPUI-CE, the GPU-accelerated UI toolkit.
Windows 10/11 x64 is the primary target; the same code builds on macOS and Linux. The idea
behind it: your file system is a workspace, not a list of rows.

| What you get | In short |
| --- | --- |
| **Browse** | Tabs, dual panes, Details / Grid / List / Columns / Photos views, breadcrumbs, saved sessions, colour tags, Shelf |
| **Move files safely** | Parallel `CopyFile2` transfers, a conflict prompt (replace / skip / keep both), a crash-safe resume journal, verified copies |
| **Find space** | `$MFT`-powered disk analyzer with treemap, sunburst, largest files, snapshots and diff |
| **Clean up** | Junk Cleaner with a PC Manager-class rule catalog, safe/advanced ranking, deep clean with progress |
| **Uninstall deeply** | Installed-app inventory across registry, Store/AppX and Chocolatey, batch removal, leftover scanner, quarantine |
| **Search instantly** | Per-drive name index and quick search (`Alt Space` system-wide), across files, apps, settings and arithmetic |
| **Preview & play** | Quick look for almost anything, universal media engine with hardware decoding, waveform, PiP and subtitles |
| **Connect** | Network shares, FTP/SFTP, Nearby Send to other computers on your LAN |
| **Integrate** | Own tabbed Properties sheet, Send to, native Explorer context menu, drag & drop both ways, Explorer menu entries |

## Download

Grab the latest release from [GitHub Releases](https://github.com/borhanrahi/rustex/releases):

- **Windows installer** - `RustEx-Setup-<version>.exe` (Start-menu entry, uninstaller, optional desktop shortcut)
- **Portable Windows exe** - `rustex-windows-x64.exe`, nothing to install
- **Linux** - `.deb`, `.rpm` and `.AppImage` packages
- **macOS** - `.dmg` with the app bundle

Windows 10/11 x64 is the primary target; the same code builds on Linux and macOS.

> **Tip: run as administrator for the fastest disk scans.** With admin rights the
> Disk Analyzer reads the NTFS `$MFT` directly - millions of files in seconds instead of
> walking folder by folder - and that one read also stores the drive index, so every later
> folder scan is instant. Everything else works without it; use **Read with administrator**
> on the analyzer page if you only need it there.

Builds are not code-signed yet, so Windows SmartScreen may warn on first run
(**More info → Run anyway**) and a single antivirus engine may flag the installer as a
false positive. Every release ships a `SHA256SUMS.txt` so you can verify your download.

Versions are automatic: every release build takes the next patch version after the newest
`v*` tag (the tag itself wins when you push one), so there is nothing to edit by hand.

## Features

| Area | What it does | Status |
| --- | --- | --- |
| **Explorer shell** | Tabs, breadcrumbs, history, sortable virtualized list, grid with image thumbnails, search, command palette, details inspector, drives with live capacity, rename, new folder/file, multi-select, Recycle Bin, copy/cut/paste with background progress, quick look, right-click menu, terminal here, hover tooltips on icon controls | ✅ shipped |
| **Tabs, panes and views** | Tab drag-out into a window, pinned/named tabs, saved sessions (auto-restored plus named), dual pane + pane compare, responsive layout on narrow windows, Details/Grid/List/Columns/Photos views, grouping, per-folder layout memory, preview pane, colour tags, Shelf | ✅ shipped |
| **Files and transfers** | Fast Win32 listing, streamed batches, bulk rename with tokens, undo/redo, parallel `CopyFile2` with restartable partials + verification + crash-safe resume journal, paste conflict prompt, fast Recycle Bin, folder sizes on demand, Send to, drag & drop both ways, native Explorer menu | ✅ shipped |
| **Properties and columns** | Own tabbed Properties sheet (General, Shortcut, Compatibility, Security, Details, Digital signatures, Sharing, Customize, Hashes) and configurable Details columns with sort and grouping | ✅ shipped |
| **Remote locations** | Network shares (hosts and shares discovered, UNC folders browsed), FTP and SFTP (browse, preview, open, new folder, rename, delete, upload, password and host-key prompts, remembered servers) | ✅ shipped |
| **Junk Cleaner** | PC Manager-class catalog (system, apps, browsers, dev caches, usage traces), Safe/Advanced ranking, recommended selection, Recycle Bin, Deep Clean with live progress and an admin-restart flow, open-app protection | ✅ shipped |
| **Disk analyzer** | NTFS `$MFT` scan with a parallel fallback, `$MFT` for any folder through the administrator read, treemap, sunburst, largest files, junk presets, snapshot save/diff, on-disk scan index, CSV/JSON export, sparse/compressed/extra-stream reporting | ✅ shipped |
| **Storage tools** | Drive cards, space categories, duplicate finder, large/old files, empty-folder removal, drive health (NVMe SMART), low-disk warning (threshold, Dashboard notice, tray balloon) | ✅ shipped |
| **Deep uninstaller** | Installed-app inventory (registry both views, Store/AppX, Chocolatey, unregistered folders), search and filters, single and batch removal, force remove for broken entries, startup manager, game libraries, leftover scanner with confidence scoring, Quarantine with Restore/Delete | ✅ shipped |
| **Quick look** | Spacebar previews for images, Markdown, text or code, PDF pages, fonts, audio/video cover art or first frame, plus type, size, time and path | ✅ shipped |
| **Archive VFS** | Browse and extract `.zip`, `.rar`, `.7z`, `.tar`, `.tar.gz`/`.tgz`, `.iso` like folders; create ZIP/7z/tar.zst | ✅ shipped |
| **Media engine** | Universal audio/video playback with hardware decoding, waveform scrubber, PiP, helper process, extended viewers (archive, CSV, email, hex, info, RTL Markdown, zoom/compare, documents), thumbnail cache | ✅ shipping (v1) |
| **Search** | Name index per drive (`$MFT` or parallel walk, persisted) and quick search across apps, files, folders, bookmarks, Windows settings and arithmetic; recency and learned-pick ranking | ✅ shipping (v1) |
| **Organizer and Convert** | Rules-based organizer (conditions on name/extension/kind/size/age; move, folder or rename templates, Recycle Bin; preview + undo) and Convert for pictures, tables, documents, archives and media | ✅ shipping (v1) |
| **Nearby Send** | Send files and folders to the same app on other computers: mDNS discovery, encrypted QUIC (TLS 1.3), six-digit pairing, resumable verified transfers | ✅ shipped |
| **Themes and workspace** | Light/dark theme switch with six accent colours in Settings (shipped); still planned: theme folders + icon themes, toolbar layout editor, keymap editor, speed test, folder tree and bookmarks bar, quick commands/aliases, open-with rules, background/tray resident mode and fast start (the weekly GitHub update check ships) | 🚧 in progress |
| **Uninstaller second pass** (planned) | Browser extensions, other-account apps, install dates, running detection, install monitoring and trace export/import, scheduled-task leftovers, hidden programs, uninstall history, Windows optional features | ⏳ planned |
| **Extras and localization** | Start with Windows, the Windows tools launcher, the Dashboard system health score, a small CLI (`--version` / `--help`), the Junk Cleaner restore-point action and a searchable language picker (52 languages, Fluent) ship; still planned: junk-files pattern scan, cookies to preserve, delete locked files on reboot, shred modes, scheduled clean, tray quick clean, translating every screen | 🚧 in progress |
| **Optional ecosystem** (later) | Window switcher, screen snip + OCR, Dock/Start/taskbar shell experiments, jump lists, widgets, add-ons store, control centre toggles | 🔬 research |

The design notes and slice plan behind the speed work come from an MIT-licensed reference
file manager; see [UPGRADE\_PLAN.md](UPGRADE_PLAN.md) sections 9-14.

## Built with

- **UI:** [GPUI-CE](https://gpui-ce.github.io) - GPU-accelerated, hybrid immediate/retained mode UI in pure Rust
- **Core:** Rust 2024, the `windows` crate for native Windows APIs, `rayon` for parallel scans and transfers
- **Design:** Kestrel v3 - dark workspace with the Amber accent by default, a light lavender palette and six accent colours in Settings (see [DESIGN.md](DESIGN.md))
- **Branding:** the RustEx mark and wordmark live in [assets/logo](assets/logo) (see [BRAND.md](assets/logo/BRAND.md))

## Project layout

```
.
├── apps/
│   └── desktop/                  # GPUI-CE desktop app
│       ├── assets/               # fonts, icons, embedded logo
│       └── src/app/components/   # one Rust module per UI component
├── crates/
│   ├── core/                     # shared domain types (entries, drives, locations, apps, leftovers)
│   ├── vfs/                      # filesystem layer (listing, drives, scan, $MFT, cache, transfers, cleanup)
│   └── nearby/                   # Nearby Send: mDNS discovery, QUIC/TLS 1.3, pairing, transfers
├── assets/logo/                  # brand kit (SVG masters, variants, ICO, guidelines)
├── packaging/                    # Windows installer, Linux packages, macOS bundle
├── DESIGN.md                     # Kestrel v3 design system
├── STATUS.md                     # what ships, what is in progress, what is pending
├── AGENTS.md                     # component rules and task flow
└── Cargo.toml                    # Rust workspace
```

## Building from source

You need stable Rust plus the platform toolchain GPUI needs - on Windows a linker (MSVC
build tools + Windows SDK, or the GNU toolchain), on macOS Xcode, on Linux the
Wayland/X11 development packages.

```sh
cargo run -p rustex
```

Release build:

```sh
cargo build --release -p rustex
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
| `Alt Enter` / `Shift F10` | Properties / native Explorer menu |
| `Alt Left` / `Alt Right` / `Alt Up` | Back / forward / up |
| `Ctrl C` / `Ctrl X` / `Ctrl V` | Copy / cut / paste |
| `Ctrl Shift N` / `Ctrl Shift T` | New folder / terminal here |
| `Ctrl Shift J` / `Ctrl Shift U` / `Ctrl Shift D` | Junk Cleaner / Uninstaller / Disk Analyzer |
| `Ctrl Shift F` / `Alt Space` | Quick search (`Alt Space` works system-wide) |
| `Page Up` / `Page Down` | Previous / next page of quick-search results |
| `Ctrl Shift B` / `Ctrl Shift E` | Dual pane / preview pane |
| `Ctrl Shift S` / `Ctrl Shift O` | Saved sessions / open folder in a new window |
| `Ctrl Shift A` | Add selection to the Shelf |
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
2. **Disk analyzer & storage tools** - `$MFT` scan, treemap, sunburst, snapshots, excluded-folder reporting, sparse/compressed/stream counts, CSV/JSON export, atomic SWR index (shipping); remaining: browsable alternate data streams, live progress tree, incremental USN journal deltas.
3. **Fast listing and copy engine** - batched Win32 listing, parallel `CopyFile2` with restartable/verified copies, crash-safe journal + resume, conflict prompt, fast Recycle Bin (shipping); remaining: disk-kind tuning and read-ahead.
4. **Tabs, panes, views and preview** - drag-out windows, saved sessions, dual pane, folder compare, all five views, grouping, layouts, preview pane, colour tags, Shelf (shipping); polish: multi-column sort, auto columns, justified Photos, per-tab splits, off-UI preview loads, extended viewers.
5. **Files and shell** - undo/redo, bulk rename, folder sizes on demand, Properties sheet and columns, Send to, drag & drop both ways, Explorer menu registration, native Explorer menu (shipping); remaining: `IFileOperation`, hash/diff/log/Git column.
6. **Remote locations** - network shares, FTP and SFTP (shipping); polish: tag sorting, OpenSSH agent SFTP, WinINet FTP proxy, live host validation.
7. **Archive VFS** - browse and extract zip, rar, 7z, tar, tar.gz and iso (shipping); create ZIP/7z/tar.zst, edit inside archives, password-protected reads.
8. **Nearby Send** - cross-platform nearby-device transfer (shipping).
9. **Search, organizer and convert** - name index + quick search ship; remaining: incremental USN deltas, web fallback, global hotkey while resident. Organizer and Convert ship.
10. **Media engine & quick look** - embedded playback, waveform scrubber, PiP, preview helper, extended viewers, thumbnail cache.
11. **Themes, workspace and background** - theme folders/icon themes, toolbar layout and keymap editors, speed test, folder tree, bookmarks bar, quick commands, open-with rules, background/tray resident mode, fast start; the weekly update check ships.
12. **Uninstaller depth** - browser extensions, other-account apps, install dates, running detection, install monitoring/traces, scheduled-task leftovers, hidden programs, uninstall history, Windows optional features/updates.
13. **Extras and localization** - start with Windows, Windows tools launcher, system health score, CLI basics, the restore-point action and the Fluent language picker (52 languages, chrome translated so far) ship; remaining: junk-files pattern scan, cookies to preserve, delete on reboot, shred modes, scheduled clean, tray quick clean, size units, backup manager, startup polish, translating the rest of the UI.
14. **Optional ecosystem** - window switcher, screen snip + OCR, shell experiments, jump lists, widgets, add-ons store.

## Contributing

Issues and pull requests are welcome - see [CONTRIBUTING.md](CONTRIBUTING.md). `main` is
protected: pull requests are never auto-merged, and only the maintainer merges them after
review and tests. The component rules live in [AGENTS.md](AGENTS.md), and the app is MIT
licensed, so forks and reuse are fine too.

## License

[MIT](LICENSE) © 2026 Borhan Uddin.
