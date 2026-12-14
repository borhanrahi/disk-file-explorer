# STATUS

What actually exists in the tree today, what is half-built, and what still needs code.

Last verified: `cargo check --workspace` passes on the whole workspace.

## Shipping

### Explorer shell (native GPUI)

Every item in the README claim is implemented, not stubbed:

| Feature | Where |
| --- | --- |
| Tabs (new / close / cycle) | `state.rs` (`Tab`), `components/tab_strip.rs`, `components/keys.rs` |
| Breadcrumbs + path editing | `components/address_bar.rs` |
| Back / forward history | `state.rs` (`Tab::history`), `components/address_bar.rs` |
| Sortable virtualized list | `components/file_list.rs` (`uniform_list`), `components/sort_menu.rs` |
| Grid view | `state.rs` (`ViewMode`), `components/file_list.rs`, `components/command_bar.rs` |
| Instant search | `components/address_bar.rs`, `filter` in `app.rs` |
| Command palette | `components/palette.rs`, `components/palette_items.rs` |
| Details inspector | `components/details.rs` |
| Drives with live capacity | `crates/vfs/src/drives.rs`, `components/sidebar.rs` |
| Rename | `app.rs` (`name_edit`), context menu, palette, `F2` |
| New folder | `app.rs`, context menu, sidebar, palette |
| Recycle Bin delete | `app.rs::delete_selected` (`trash` crate) |
| Copy / cut / paste | `app.rs` (`copy_path`, `move_path`, `unique_target`) |
| Quick look (basic) | `components/quick_look.rs` |
| Right-click menu | `components/context_menu.rs` |
| Terminal here | `app.rs::open_terminal_at` (Windows Terminal, PowerShell fallback) |
| Realtime refresh + scan cache | `app.rs` (`start_watcher`, `scan_cache`) |

## In progress

### Disk analyzer

- `crates/vfs/src/scan.rs` walks a folder tree without following links and
  parallelizes the top-level folders; there is no entry cap - each folder's child
  list is trimmed incrementally so huge folders stay bounded.
- `components/disk_usage.rs` keeps the quick modal: total size, stacked bar and the
  12 largest items.
- `components/disk_analyzer.rs` is the full page: folder table, extension breakdown,
  treemap, sunburst, largest files, junk presets, snapshot save/diff, and an
  admin-restart offer only when a drive cannot be read.
- The `$MFT` fast path (`crates/vfs/src/mft.rs`) reads the whole table for drive
  roots when the process is elevated, with the recursive walk as fallback.
  Measured on `C:\`: 1.54M files, 329k folders, 215 GB in ~3.6 s - disk-bound, the
  warm run costs the same because the table is several GB. Folder scans stay
  sub-second, and results are cached, so revisits are instant.
- The scan index (`crates/vfs/src/cache.rs`) keeps the last `$MFT` tree on disk with
  the NTFS USN journal position. It is reused only when the journal proves the
  volume is unchanged, and dropped otherwise - applying journal deltas to the
  stored tree, instead of requiring a completely quiet volume, is the next step.

### Storage & cleanup

- `components/storage.rs`: drive cards (click opens the drive in the file manager),
  space breakdown by category, junk cleanup with checkbox selection, a duplicate
  finder with Recycle-Bin delete, large and old file lists, and empty-folder
  removal.

### Deep uninstaller

- `crates/vfs/src/apps.rs` + `leftovers.rs` produce an installed-app inventory and a
  leftover report with confidence scoring.
- `components/uninstaller.rs` renders the page and runs uninstall commands.
- Remaining: batch-removal polish, registry leftovers review flow.

### Quick look

- Images, text/code, Markdown and metadata render today.
- Remaining: PDF, fonts, audio/video (needs the media engine).

## Not started (README roadmap)

- **Archive VFS** - browse `.zip`, `.rar`, `.7z`, `.tar`, `.iso` without extracting also create suppoort for extrat them.
- **Media engine** - hardware-decoded playback, waveform scrubber, PiP.
- **WizTree-class $MFT parsing** - raw NTFS `$MFT`, USN journal watcher, snapshots.
- **GPU visualizations** - treemap and sunburst over the real scan.
- **Windows shell integration** - native context menus, drag & drop, `IFileOperation`,
  undo history, properties dialog.
- **Bulk rename / "set as default file manager"**.

## Architecture

- One crate for the desktop app: `apps/desktop` with `Cargo.toml`.
- UI components are Rust modules in `apps/desktop/src/app/components/`, registered in
  `components/mod.rs`, each owning its own `impl ExplorerApp` block.
- `app.rs` owns shared state (`ExplorerApp`), cross-module value types and `render`.
- `crates/core` holds domain types (entries, drives, locations, apps).
- `crates/vfs` holds the file-system layer (local listing, drives, scan, apps,
  leftovers).

## Quality gates

```sh
cargo check --workspace
cargo clippy --workspace
cargo fmt --check
cargo test --workspace
```

Run them before calling a slice done. `cargo check --workspace` is the per-commit gate.
