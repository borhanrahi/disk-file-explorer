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
| Grid view + image thumbnails | `state.rs` (`ViewMode`), `components/file_list.rs` (`img` previews for image files), `components/command_bar.rs` |
| Instant search | `components/address_bar.rs`, `filter` in `app.rs` |
| Command palette | `components/palette.rs`, `components/palette_items.rs` |
| Details inspector | `components/details.rs` |
| Drives with live capacity | `crates/vfs/src/drives.rs`, `components/sidebar.rs` |
| Rename | `app.rs` (`name_edit`), context menu, palette, `F2` |
| New folder / new text file | `app.rs` (`new_folder`, `new_file`), context menu, sidebar, palette |
| Select all | `components/keys.rs` (`Ctrl A`) |
| Recycle Bin delete | `app.rs::delete_selected` (`trash` crate) |
| Copy / cut / paste | `crates/vfs/src/transfer.rs` (parallel copy, byte progress, cancel), `app.rs` (clipboard, `paste`, `unique_target`), dock progress pill |
| Quick look (basic) | `components/quick_look.rs` |
| Right-click menu | `components/context_menu.rs` |
| Terminal here | `app.rs::open_terminal_at` (Windows Terminal, PowerShell fallback) |
| Junk Cleaner page | `components/junk_cleaner.rs`, `junk_locations`/`junk_is_safe` in `crates/vfs/src/locations.rs` |
| Realtime refresh + scan cache | `app.rs` (`start_watcher`, `scan_cache`) |

## In progress

### Disk analyzer

- `crates/vfs/src/scan.rs` walks a folder tree without following links and
  parallelizes child folders at every level; there is no entry cap - each folder's
  child list is trimmed incrementally so huge folders stay bounded.
- `components/disk_usage.rs` keeps the quick modal: total size, stacked bar and the
  12 largest items.
- `components/disk_analyzer.rs` is the full page: drive pills with free space,
  folder table, extension breakdown, treemap, sunburst, largest files, junk presets,
  snapshot save/diff, and an admin offer only when a drive really cannot be read.
- The `$MFT` fast path (`crates/vfs/src/mft.rs`) reads the whole table for drive
  roots when the process is elevated, with the recursive walk as fallback. Measured
  on this machine: `C:\` (SSD, 1.54M files, 329k folders, 215.5 GB) in ~1.3-3 s
  depending on cache state; `F:\` (HDD, 2M files, 206 GB) in 33 s - WizTree needs
  39 s on the same drive. Disk-bound on HDDs by nature.
- Folder walks are fully parallel: `C:\Users\...` with 1.15M files went from 4.67 s
  to 1.93 s.
- The scan index (`crates/vfs/src/cache.rs`) keeps the last `$MFT` tree on disk with
  the NTFS USN journal position. It is reused when the journal is unchanged, or for
  up to 5 minutes when it moved. **Needs more testing**: journal deltas are not
  applied to the stored tree yet, so a busy drive still falls back to a full scan
  after the grace period, and a reused index can be minutes stale.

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
- **Incremental scan index** - apply USN journal deltas to the stored tree instead of
  rescanning once the 5-minute grace expires (the `$MFT` read and snapshots exist).
- **Richer visualizations** - treemap drill-down and an animated sunburst (the first
  treemap and canvas sunburst exist).
- **Windows shell integration** - native context menus, drag & drop, `IFileOperation`,
  undo history, properties dialog.
- **Bulk rename / "set as default file manager"**.

## Needs testing

- Scan index reuse: a cached drive reopens instantly, and rescans after edits (both
  the journal-match and the TTL path).
- Admin restart: UAC approve and cancel on debug and release; the old window closes
  itself once the elevated one starts.
- File transfer: the dock progress pill, cancel mid-copy (no partial target left), and a cut clearing the clipboard only after success.
- Right-click target menu from the analyzer and storage pages (Open, new tab,
  rename, delete, properties).
- Junk cleanup: selection totals, Proceed, locked files skipped.
- Duplicate delete: the first copy is kept, the rest go to the Recycle Bin.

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
