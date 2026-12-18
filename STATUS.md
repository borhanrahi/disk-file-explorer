# STATUS

What actually exists in the tree today, what is half-built, and what still needs code.

Last verified: 2026-12-18 - `cargo check --workspace`, `cargo test --workspace`
(146 passed, 1 ignored), `cargo build -p disk-file-explorer`, and launch smoke tests on
Windows including dual-pane screenshots at 1040x720 and 900x640 and a hover-tooltip check.

## Shipping

### Kestrel shell (native GPUI)

Kestrel v3 design system (`DESIGN.md`): lavender light workspace, periwinkle accent, pastel
category colors, embedded Instrument Sans / Mulish / Source Code Pro and Solar icons.

| Feature | Where |
| --- | --- |
| Tabs (new / close / cycle / `Ctrl 1-9`) | `state.rs` (`Tab`), `components/tab_strip.rs`, `components/keys.rs` |
| Breadcrumbs + path editing | `components/address_bar.rs` |
| Back / forward / up history | `state.rs` (`Tab::history`), `components/address_bar.rs` |
| Sortable virtualized list | `components/file_list.rs` (`uniform_list`), `components/sort_menu.rs` |
| Grid view + image thumbnails | `state.rs` (`ViewMode`), `components/file_list.rs` (`img` previews) |
| Instant search | `components/address_bar.rs`, `filter` in `app.rs` |
| Command palette | `components/palette.rs`, `components/palette_items.rs` |
| Details inspector (overlay) | `components/details.rs` |
| Drives with live capacity | `crates/vfs/src/drives.rs`, `components/sidebar.rs` |
| Rename | `app.rs` (`name_edit`), context menu, palette, `F2` |
| New folder / new text file | `app.rs` (`new_folder`, `new_file`), context menu, sidebar, palette |
| Multi-select (Ctrl / Shift click) + `Ctrl A` | `app.rs` (`select_click`, `select_all`), `components/keys.rs` |
| Recycle Bin delete | `app.rs::delete_selected` (`trash` crate) |
| Copy / cut / paste | `crates/vfs/src/transfer.rs` (parallel copy, byte progress, cancel), `app.rs` (clipboard, `paste`, `unique_target`), dock progress pill |
| Quick look (basic) | `components/quick_look.rs` |
| Right-click menu | `components/context_menu.rs` |
| Terminal here | `app.rs::open_terminal_at` (Windows Terminal, PowerShell fallback) |
| Realtime refresh + scan cache | `app.rs` (`start_watcher`, `scan_cache`) |
| Floating dock | `components/dock.rs` |
| Dashboard (default launch page) | `components/dashboard.rs` - drives, junk total, biggest apps, drive health |

### Tabs, panes, views, preview

| Feature | Where |
| --- | --- |
| Pinned / named tabs, tab menu | `state.rs` (`Tab::pinned`, `Tab::name`), `components/tabs.rs`, `components/tab_strip.rs` |
| Tab drag-out into a window | `components/tab_strip.rs` (drag below the strip), `tabs.rs::move_tab_to_new_window`, `ExplorerApp::new_window` |
| Saved sessions | `crates/vfs/src/settings.rs` (`SavedSession`), auto-save/restore in `app.rs`, `components/sessions.rs` overlay |
| Dual pane + pane compare | `state.rs` (`Pane`), `components/panes.rs` (`explorer_workspace`, `compare_modal`), `state.rs::compare_listings` |
| Details / List / Grid / Columns / Photos views | `state.rs` (`ViewMode`), `components/file_list.rs`, `components/column` tracks in `state.rs::build_columns` |
| Grouping (name, type, modified, size) | `state.rs` (`GroupBy`, `grouped_rows`), `file_list.rs` group rows |
| Per-folder layout memory | `settings.rs` (`FolderLayout`), `app.rs::apply_folder_layout` / `remember_layout` |
| Right-side preview pane | `components/side_preview.rs`, shared renderer in `quick_look.rs::preview_body_for` |
| Colour tags | `settings.rs` (`tags`), `components/tags.rs` swatches, dots in `file_list.rs`, details row |
| Shelf | `settings.rs` (`shelf`), `components/shelf.rs` panel, context menu / `Ctrl Shift A` |
| Responsive shell | window-size helpers in `app.rs` (`sidebar_width`, `pane_width`, `compact_pane`, `tight_pane`), compact command bar and address bar, dense file rows, fitting columns/preview widths, compact tab strip and dock, modal sizes clamped to the window |
| Hover tooltips | `ui::tooltip` / `ui::Tooltip` on icon controls (toolbar, navigation, tabs, dock, details, compare) with action names and shortcuts |

### Remote locations

| Feature | Where |
| --- | --- |
| Network computers and shares | `crates/vfs/src/network.rs` (`NetServerEnum`, `NetShareEnum`, `NetworkVfs`), sidebar NETWORK section, palette |
| FTP | `crates/vfs/src/ftp.rs` (own RFC 959 client, passive mode, UNIX + DOS listings, upload/delete/mkdir/rename), `remote.rs` dispatch |
| SFTP | `crates/vfs/src/sftp.rs` (russh + russh-sftp, key + password sign-in, known_hosts check, upload/delete/mkdir/rename) |
| Connect prompt, password and host-key questions | `components/remote.rs`, `crates/vfs/src/remote.rs` (`RemoteQuestion`), sidebar REMOTE section, bookmarks in `settings.rs` |

### Window and elevation

- One process: `crates/vfs/src/elevate.rs` claims a named single-instance mutex
  (`claim_single_instance`). A second normal launch focuses the open window and exits.
- Inside the process a tab can be dragged out (or "Move to new window") to open a second
  window with its own explorer at the same folder; the main window keeps the saved session.
- Admin relaunch (Junk Cleaner, Uninstaller, Disk Analyzer) passes `--replace`: the new
elevated process takes the mutex, focuses the old window, and the old window quits (with a
  1.2 s watchdog exit) so only one window stays. `relaunching` guards repeat clicks.

### Junk Cleaner / Deep Clean

- `crates/vfs/src/clean/cleaners.json` - 47 data-driven rules across Windows system,
  application caches, browser data, developer caches, usage traces and custom/imported
  groups, each normalized to an `actions` array. Rules whose software is absent are hidden
  by `requires` probes (paths/globs or HKCU/HKLM keys).
- `crates/vfs/src/clean/` - every action has a read-only scan half and an execute half:
  delete (glob-aware), shell, sqlite.vacuum, winreg, json, cookie, chrome.autofill /
  keywords / history, mozilla.url.history / favicons, deepscan and wipe.free_space.
  Measured sizes, locked/denied counts and `needs_admin` travel with each rule; the SQLite
  actions use bundled `libsqlite3-sys`, so nothing extra is installed.
- Safety guards (`clean/guards.rs`) - 31 protected system paths plus user folders, drive and
  profile roots, and user exclusions in `clean_exclusions.txt` layered on top of the
  defaults. The 24 h age guard is intentionally omitted.
- User rules - custom locations saved to `clean_rules.json` (`add_custom_location`) and
  BleachBit XML import (`import_bleachbit_into_user_rules`); both are library APIs today.
- Job runner - `JobStatus` carries shared progress, the cancel flag and the current rule. A
  clean checks cancel between rules so the running rule finishes; a scan stops between
  rules. Rules marked `needs_admin` are handed to a short-lived elevated `--clean-worker`
  process as a job JSON with the parent-computed exclusions and answer through an outcome
  file, so the window never restarts.
- `components/junk_cleaner.rs` - six grouped categories with per-rule rows (Safe/Advanced,
  Admin, locked and denied badges, measured size), Recommended / Select all / Clear,
  Recycle Bin row with its real size, scan and clean panels with Cancel, open-app warnings,
  two-step Deep Clean selection (everything except app/browser data plus Recycle Bin) and
  a separate Wipe free space action via `--clean-wipe`.
- `crates/vfs/src/cleanup.rs` - tolerant deletion helpers, `CleanProgress` atomics, Recycle
  Bin size and emptying; `processes.rs` detects running browsers/apps for the warnings.

### Storage tools

- `components/storage.rs`: drive cards with used/free bars (click opens the drive in the
  file manager), space categories (drive-level buckets on a drive root, file-type buckets
  inside a folder, each with its share), duplicate finder (size grouping, 64 KB head hash,
  then full hash for files up to 64 MB; shows 12 groups and Recycle-Bin deletes extra
  copies), large and old file lists (top 10 each), empty-folder detection and removal, and
  the drive-health card.
- Drive-health card shows what ships: unelevated `Get-PhysicalDisk` identity and Windows
  health verdict; unelevated NVMe SMART log page 0x02 (wear, temperature, power-on hours,
  available spare, power cycles, unsafe shutdowns, media errors, critical Warning badge);
  a `Read as administrator` button that runs the short-lived `--health-helper <out.json>`
  with one UAC prompt for Windows reliability counters (SATA wear, temperature, hours).
  SMART numbers win over Windows numbers, the source is labelled SMART or Windows, life
  remaining is shown as a bar only from a real wear reading, and missing counters stay
  null with a short note instead of an invented value.

### Deep uninstaller (v1)

- `crates/vfs/src/apps.rs` + `leftovers.rs` produce an installed-app inventory (registry,
  both views, machine and user; Chocolatey packages; "Program Files" folders nothing
  registered claims; Microsoft Store/AppX packages) merged into one row per app, plus a
  leftover report with confidence scoring. Measured install-folder sizes are cached on disk
  (`measure_app_sizes`), and `crates/vfs/src/protection.rs` keeps Windows components and
  protected paths from being offered for removal.
- `components/uninstaller.rs` renders the page: Apps / System apps / Startup tabs, search,
  chips, multi-select, batch and single uninstall, background uninstall with refresh,
  force remove for broken entries, an entry-time admin offer (restart reopens the page),
  and a leftover review modal (all items checked, delete selected or skip, failed items
  marked for retry).
- `crates/vfs/src/startup.rs` + `crates/core/src/startup.rs` read every mechanism Windows
  starts things from: Run and RunOnce in both hives and both registry views, the policy Run
  keys, both Startup folders, scheduled tasks (through the Task Scheduler service, so no
  elevation is needed, with the `\Microsoft\` tree filtered out), automatic services
  (non-`System32` images only) and Store startup tasks. Entries carry their
  `StartupApproved` state and the On/Off toggle writes the same decision Task Manager uses.
  Read-only sources are listed with a note about where they are switched
  (Task Scheduler, `services.msc`, Settings, Group Policy) instead of a dead toggle.
- Microsoft Store/AppX packages are part of the inventory (PowerShell query, manifest display
  names, a `Remove-AppxPackage` command).
- `crates/vfs/src/games.rs` adds the launchers: Steam (`libraryfolders.vdf` +
  `appmanifest_*.acf`, plumbing filtered out), Epic (`LauncherInstalled.dat`) and GOG
  (registry per game). Games the launcher owns hand removal back to it.
- Removals go to Quarantine (`crates/vfs/src/quarantine.rs`): files are renamed into a batch,
  registry keys exported before deletion, and the Uninstaller page lists batches with
  Restore and Delete. The run reports each item that stayed behind
  (`QuarantineOutcome`), so a failed row names the process holding it
  (Restart Manager) and `Retry failed` retries just that set - as this process when it is
  already elevated, otherwise by relaunching elevated.

### Archive VFS

- `crates/vfs/src/archive.rs` browses `.zip`, `.rar`, `.7z`, `.tar`, `.tar.gz`/`.tgz` and
  `.iso` images as read-only folders: `C:\backup.zip\docs\readme.txt` lists, sorts,
  searches and opens like a normal path. `ArchiveVfs` implements `VfsProvider`; `Tab::load`
  picks it for archive paths.
- Opening an archive row enters it; Up/Back/Breadcrumbs walk out through the archive root
  to its folder. Files inside an archive open through a temp copy; quick look previews
  text, Markdown, images, PDF, fonts and covers the same way.
- "Extract here" in the right-click menu (on archive rows, analyzer targets and inside an
  archive) unpacks the archive into its containing folder in the background and reports the
  file count or the failed archives. Entry names are sanitised, so `..`, absolute paths
  and drive letters never escape the destination.
- Libraries: `zip` (zip), `unrar-rs` with pure-Rust crypto (rar), `sevenz-rust2` (7z),
  `tar` + `flate2` (tar/tar.gz), and a small built-in ISO 9660 reader with Joliet names.
- Mutating actions (rename, delete, copy/cut, paste, new folder/file, terminal) refuse
  inside an archive with a read-only notice and banner.
- Tests: `cargo test -p dfe-vfs archive` covers zip, tar, tar.gz, 7z and ISO listing,
  reading and extraction, plus path traversal rejection. RAR builds and compiles against
  `unrar-rs`; it has no fixture archive in the repo, so try one real `.rar` by hand.

## In progress

### Disk analyzer

- `crates/vfs/src/scan.rs` walks a folder tree without following links and parallelizes
  child folders at every level; there is no entry cap - each folder's child list is
  trimmed incrementally so huge folders stay bounded.
- `components/disk_usage.rs` keeps the quick modal: total size, stacked bar and the
  12 largest items.
- `components/disk_analyzer.rs` is the full page: drive pills with free space, an
  expandable folder tree (lazy children, sortable Folder / Size / Allocated / Items /
  Files / Folders / Modified columns, in-card filter on `Ctrl F`), extension breakdown,
  treemap, sunburst, largest files, junk presets, snapshot save/diff, CSV export, and an
  admin offer only when a drive really cannot be read.
- `ScanNode` carries the descendant folder count and the modified time, written through
  the scan cache; old caches rebuild the folder count from their visible children.
- Opening is cache-first: the stored tree is served immediately (`read 480 ms` on `C:\`),
  then refreshed behind the view. A drive index younger than ten minutes is reused as-is;
  an older `$MFT` index also stays when the process is not elevated, because a walk is
  slower and skips protected folders. `Rescan` still forces a read.
- An add/rename/delete inside a non-drive folder refreshes the open analyzer by itself
  (`Folder changed - refreshing`). Content-only edits need `Rescan` or the index window.
- "Read with administrator" starts a short-lived helper (`--mft-helper <path> <out>`) with
  one UAC prompt. The helper writes the tree and exits; the same window keeps its page,
  path and scroll and installs the result. The app no longer relaunches, and an elevated
  process never shows the banner.
- Time labels are honest: `read 480 ms` for a cache read, `$MFT 1.90 s` / `2.10 s` for a
  scan, plus a `cached - 6 m` chip. The snapshot diff is computed once per scan instead of
  inside render.
- The `$MFT` fast path (`crates/vfs/src/mft.rs`) reads the whole table for drive roots when
  elevated, with the recursive walk as fallback. It merges `$ATTRIBUTE_LIST` extension records,
  takes allocated sizes from runlists and cross-checks the volume against `$Bitmap`.
  Measured: `C:\` (SSD, 1.54M files) in ~1.3-3 s; `F:\` (HDD, 2M files) in 33 s vs WizTree's 39 s.
- The scan index (`crates/vfs/src/cache.rs`) keeps the last tree and serves any matching
  file; the journal no longer gates reuse, because reading it needs administrator rights.
  Folder scans are answered from the drive index as subtrees, and walk results are kept for
  drives under 600k files.
  **Still missing**: journal deltas are not applied, so changes show as a new scan.

### Quick look

- `components/quick_look.rs` previews images (PNG, JPEG, GIF, WebP, AVIF, BMP, ICO) fitted to
  the panel, Markdown (headings, lists, quotes, code fences, rules, links as text), and text or
  code (first 64 KB with a truncation note). Code files and Markdown code blocks get syntax
  colours (keywords, strings, numbers, comments, functions, type names) in a light Atom One
  style palette tuned for the preview panel.
- PDF files render through Windows' own PDF engine (`Windows.Data.Pdf` in
  `crates/vfs/src/preview.rs`): page 1 opens in the panel, arrow keys (or Page Up / Page Down)
  turn pages, and the footer shows "Page X of Y". Password-protected or broken PDFs get a note.
- Font files (TTF, OTF, TTC, OTC) are parsed with `ttf-parser` and loaded into the process only:
  family, style, glyph count, a character sample and rows from 12 to 64 px in the font itself.
- Audio and video files show their embedded cover art or first frame through the Windows shell
  thumbnail provider (`IShellItemImageFactory`); files without a picture get a note card.
  Folders get a folder note; binary files get a note instead of a preview. The panel shows type,
  size, modified time and full path.
- Remaining: audio/video playback (needs the media engine).

### Uninstaller remaining

- Nothing on the remaining list: Store/AppX/MSIX inventory, the game libraries, the
  holder-named leftover rows and the elevated retry all ship.
- Still worth testing: quarantine Restore/Delete on a real locked file.

## Not started

- **Media engine** - hardware-decoded playback, waveform scrubber, PiP.
- **Incremental scan index** - apply USN journal deltas to the stored tree instead of rescanning.
  Today the analyzer shows the old tree and refreshes on its window or on `Rescan`; it never
  reports which files were added or removed between scans.
- **Byte-budget tree folding** - fold beyond the 128-child cap so a huge drive fits a byte
  budget, with a per-extension breakdown on the folded block.
- **Analyzer exclusions** - user-picked folders/extensions honored by the scanner and reported
  as omitted.
- **Richer visualizations** - treemap drill-down and an animated sunburst.
- **Windows shell integration** - native context menus, drag & drop, `CF_HDROP` clipboard
  (copy files between this app and Explorer), `IFileOperation`, undo history, properties dialog.
- **Bulk rename**.
- **Set as default file manager**.

## Planned - file-manager reference research (2026-12-17)

From `_ref/file-manager` (see `UPGRADE_PLAN.md` sections 9-12 for the line-by-line notes):

- **Fast listing pipeline** - Win32 `FindFirstFileExW` (basic info + large fetch) instead of
  `read_dir` + per-entry `metadata`, streamed in ~512-entry batches from a worker thread, cancel
  on navigate; read-ahead when a folder is handed to the running app. Today `local.rs` lists
  with `std::fs`, stats every entry and sorts synchronously in `Tab::load()`.
- **Copy engine v2** - `CopyFile2` in parallel with `threads_for_kind` (NVMe 4-16, SATA SSD 4-8,
  network 2, HDD/USB stick 1), largest files first, per-folder write locks, rename-on-same-volume
  moves, temp-and-swap replace, conflict list UI, synced job journal + resume, Quick/Full verify,
  shell fallback. Fast Recycle Bin (one rename + `$R`/`$I` record per item on NTFS) and parallel
  permanent delete. Today `transfer.rs` uses rayon + `std::fs::copy` with none of the tuning,
  journal, conflict or verify logic.
- **Undo/redo** - record inverse of rename, copy, move, Recycle Bin delete and bulk rename.
- **Bulk rename** - pure compute/validate/swap-safe plan in core + dialog with live preview.
- **Views** - shipped in this pass: Details, Grid, List, Columns (Miller), Photos; grouping by
  name/type/date/size; per-folder layout memory. Still open: multi-column sort, auto column
  widths, justified photo rows with month headers, grouping by tag.
- **Tabs and panes** - shipped in this pass: drag tab out into a window, pin/name tabs, saved
  sessions, dual pane + folder compare. Still open: copy/move to the other pane shortcut.
- **Preview pane** - shipped: right-side pane reusing the `quick_look` renderers; Space stays the
  separate preview path. Still open: move preview loads fully off the UI thread.
- **Colour tags** - shipped: `settings.json` tags per path, colour dots in every view, Details row,
  context-menu swatches. Still open: sorting/grouping by tag, Windows `desktop.ini` tags.
- **Shelf** - shipped: staging list from several folders, floating panel, context menu +
  `Ctrl Shift A`, kept across restarts.
- **Responsive shell and tooltips** - shipped: window-width breakpoints shrink the sidebar,
  command bar, address bar, tab strip, dock and modals; dual-pane works down to ~900 px wide;
  icon-only controls carry hover tooltips with their names and shortcuts.
- **Network shares, FTP, SFTP** - shipped: `NetServerEnum`/`NetShareEnum` hosts and shares with
  UNC browsing; own FTP client over TCP; SFTP over russh with key + password sign-in,
  `known_hosts` check and per-connection password prompts.
- **Folder sizes on demand** - round-robin below-normal-priority workers, persisted provisional
  cache (fresh result replaces the guess when asked).
- **Disk usage refresh** - struct-of-arrays tree with backwards-pass totals, logical + on-disk
  sizes, recursive squarified treemap, MFT path when elevated, duplicate tab.
- **Explorer context menu and drag & drop** - native `IContextMenu` on an STA thread shown behind
  a lazy "Show more options" submenu (app menu opens instantly), Send to on its own thread,
  `CF_HDROP` drag out/in with drag image, drop targets on tabs, sidebar pins and folder rows.
- **Nearby Send (cross-platform nearby transfer) - shipped** - send files and folders to the same app on other
  computers in the same local network, AirDrop-style and off by default. New platform-free
  crate modeled on `rf-nearby`: mDNS/DNS-SD discovery (`mdns-sd`), self-signed cert identity with
  fingerprint-derived device id, mutual TLS 1.3 over QUIC (`quinn` + `rustls`/`ring`, ALPN
  versioned), six-digit pairing code derived from the TLS session, `trusted.json` trust store,
  framing (4-byte length + JSON) on a control stream, one unidirectional stream per file (4 at
  once), staging paths + BLAKE3 verify + rename, resume offsets after a broken transfer,
  safe name mapping and symlink containment, speed test, visibility off/trusted/everyone,
  accept/decline prompt with 3-minute timeout. App side: Settings > Nearby Send page, "Send to
  device" context menu, pairing dialog, offer prompt, transfer progress in the dock pill,
  received files marked as downloaded on Windows. Plan: `UPGRADE_PLAN.md` section 11.3 and
  Step 22.

## Needs testing

- Junk Cleaner: per-job elevated worker (approve and cancel), free-space wipe, custom
  rules and BleachBit import, huge caches with locked or read-only files,
  browser/app-open skip and Recycle Bin empty.
- Uninstaller: the entry admin offer (approve/cancel), leftover deletion of locked files
  (failed rows should stay checked for a retry), startup-entry removal, the startup On/Off
  toggle, Store apps in the list, and Quarantine Restore/Delete.
- Drive health: the NVMe SMART log is read directly without elevation; SATA counters and
  wear need the `Read as administrator` button (one UAC prompt, `--health-helper`). Check
  that the SMART numbers match the drive, that the card fields (life bar, wear, temperature,
  hours, SMART/Windows label, Warning badge, spare, power cycles, unsafe shutdowns, media
  errors) fit, and that the helper works when approved/cancelled.
- File transfer: dock progress pill, cancel mid-copy (no partial target left), cut clearing
  the clipboard only after success, cross-volume moves.
- Scan index reuse: a cached drive reopens instantly; a drive index younger than ten minutes
  skips the refresh; an older `$MFT` index is kept when not elevated and replaced by an elevated
  read when the helper is approved.
- Read with administrator from the disk analyzer: approve and cancel. Approve must keep the same
  window on the same page, show no second window, drop the banner, and install the `$MFT` tree;
  cancel must only report that the read was cancelled.
- Folder auto-refresh: adding, renaming or deleting a file in an open non-drive folder updates
  the analyzer within a few seconds (`Folder changed - refreshing`).
- Right-click target menu from the analyzer and storage pages.
- Duplicate delete: the first copy is kept, the rest go to the Recycle Bin.
- Admin relaunch from Junk Cleaner, Uninstaller and Disk Analyzer: approve keeps exactly one
  window (the new elevated one) on the same page; cancel leaves the old window open.
- Dashboard: drives, junk total, biggest apps and drive health load on launch.
- Storage tools: drive cards open the drive, category shares add up, large/old lists and
  empty-folder removal.
- Responsive shell: resize a dual-pane window from ~1440 down to ~900 wide and back; both
  panes stay inside the window, toolbars collapse to icons, breadcrumbs show tail crumbs,
  Miller columns keep about two columns in view, and modals (compare, sessions, palette,
  connect) fit the window.
- Tooltips: hover the toolbar, navigation, tab strip, dock and details icons; each shows its
  name and shortcut, including Compare panes in the view menu.

## Architecture

- One crate for the desktop app: `apps/desktop` with `Cargo.toml`.
- UI components are Rust modules in `apps/desktop/src/app/components/`, registered in
  `components/mod.rs`, each owning its own `impl ExplorerApp` block (`AGENTS.md`).
- `app.rs` owns shared state (`ExplorerApp`), cross-module value types and `render`.
- `crates/core` holds domain types (entries, drives, locations, installed apps, leftovers).
- `crates/vfs` holds the filesystem layer: local listing, drives, scan, `$MFT`, cache,
  transfers, processes, apps, leftovers and cleanup.

## Quality gates

```sh
cargo check --workspace
cargo clippy --workspace
cargo fmt --check
cargo test --workspace
```

Run them before calling a slice done. `cargo check --workspace` is the per-commit gate.


----
