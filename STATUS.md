# STATUS

What actually exists in the tree today, what is half-built, and what still needs code.

Last verified: 2026-12-20 - GNU toolchain: `cargo test -p dfe-core -p dfe-vfs` (dfe-vfs: 217
passing, 2 ignored; the ignored live GitHub API test was run separately with `--ignored` and
passed), `cargo build -p rustex` and launch smoke tests on Windows (window opens
and closes clean; the native Explorer menu opens and closes without blocking the app).
Earlier passes (2026-12-19): `cargo check --workspace` (zero warnings), `cargo test -p dfe-core
-p dfe-vfs` (39 + 193 passing), and the Windows feature checks - Media Engine `--play`,
quick search (Alt+Space and `Ctrl+Shift+F`), Disk Analyzer tabs, Organizer preview/undo,
Convert targets, saved-session restore and dual-pane layouts.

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
| Theme switch (light/dark, six accents, kept in settings) | `theme.rs` (`Palette`, `apply`), Settings > Appearance in `components/nearby.rs` |
| Start with Windows, Windows tools launcher | `crates/vfs/src/shell.rs` (per-user Run key), Settings cards in `components/nearby.rs` |
| System health score | `components/dashboard.rs` (`system_health`: free space, drive wear, junk) |
| Language picker (52 languages, Fluent messages, chrome strings) | `i18n.rs` (`fluent-bundle`, one `.ftl` per language in `apps/desktop/locales/`), Settings > Language in `components/nearby.rs`, `settings.json` (`language`) |
| Tabbed Properties sheet (General…Hashes, share permissions, Alt+Enter) | `components/properties.rs`, `crates/vfs/src/properties.rs` |
| Configurable Details columns, sort and grouping | `state.rs` (`Column`, `SortKey`, `GroupBy`), `components/file_list.rs`, `components/view_menu.rs`, `components/sort_menu.rs` |
| Weekly GitHub update check + in-app installer handoff | `crates/vfs/src/update.rs`, `components/update.rs` |
| Drives with live capacity | `crates/vfs/src/drives.rs`, `components/sidebar.rs` |
| Low disk warning | `crates/vfs/src/low_disk.rs` (fixed drives, 0/5/10/15% setting default 10, <8 GB skipped, ≥100 GB free never low, tray notification at most once per drive per local day in `lowDiskNotified.json`), `components/low_disk.rs` (Settings card, Dashboard notice, 60 s then 5 min check), `apps/desktop/src/tray.rs` (tray balloon, click focuses window) |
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
| Saved sessions | `crates/vfs/src/settings.rs` (`SavedSession`), auto-save in `app.rs`, restore only from the `components/sessions.rs` overlay. Normal launch always opens the Dashboard with one fresh tab; there is no auto-restore on launch. |
| Per-tab page state | `state.rs` (`Tab::page`), `app.rs::sync_page_from_active_tab` and `navigate_keep_page`: every tab keeps its own page, switching, closing or pinning a tab re-syncs the page, refreshes the tab title, closes the disk-usage modal and cancels a scan that no longer belongs to the page, then runs the page's hooks (analyzer/storage scan, dashboard junk + health, uninstaller apps) |
| Dual pane + pane compare | `state.rs` (`Pane`), `components/panes.rs` (`explorer_workspace`, `compare_modal`), `state.rs::compare_listings` |
| Details / List / Grid / Columns / Photos views | `state.rs` (`ViewMode`), `components/file_list.rs`, `components/column` tracks in `state.rs::build_columns` |
| Grouping (name, type, modified, created, accessed, size, extension) | `state.rs` (`GroupBy`, `grouped_rows`), `file_list.rs` group rows |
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
  leftover report with confidence scoring. The inventory is cached to `apps-cache.json`, so
  the page paints instantly on the next launch (including the admin relaunch) while a fresh
  read (~4 s, mostly the Store query) runs off the UI thread. Measured install-folder sizes
  are cached on disk (`measure_app_sizes`), and `crates/vfs/src/protection.rs` keeps Windows
  components and protected paths from being offered for removal.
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

- `crates/vfs/src/archive.rs` browses `.zip`, `.rar`, `.7z`, `.tar`, `.tar.gz`/`.tgz`,
  `.tar.zst`/`.tzst` and `.iso` images as folders: `C:\backup.zip\docs\readme.txt` lists,
  sorts, searches and opens like a normal path. `ArchiveVfs` implements `VfsProvider`;
  `Tab::load` picks it for archive paths. Opening an archive row enters it; Up/Back/
  Breadcrumbs walk out through the archive root to its folder. Files inside an archive
  open through a temp copy; quick look previews text, Markdown, images, PDF, fonts and
  covers the same way.
- Create: right-click a selection, open the `Add to archive` flyout and pick ZIP, 7z,
  tar.zst or RAR (`add_selection_to_archive`) - the archive lands next to the files with a
  unique name in the background. `dfe_vfs::create_archive` writes ZIP, 7z, tar, tar.gz and
  tar.zst to a temp file and swaps it in, so a failure leaves nothing half-written. RAR is
  written through an installed WinRAR (`Rar.exe`, found in Program Files, on PATH or via
  `DFE_RAR`); `can_create_rar` reports whether a writer is available and the flyout hints
  when it is not.
- Edit inside an archive: rename (F2), delete, new folder, new text/note/JSON/bitmap file
  and paste from disk all write back through `dfe_vfs::edit_archive` in the background:
  changes go through `ArchiveChange` (`Add`, `CreateFolder`, `Write`, `Delete`, `Rename`),
  are applied in a scratch folder, repacked in the same format and swapped in; entry names
  are sanitised so `..`, absolute paths and drive letters are rejected. RAR and ISO stay
  read-only; cut into an archive and terminal here are refused with a notice.
- "Extract here" in the right-click menu (on archive rows, analyzer targets and inside an
  archive) unpacks the archive into its containing folder in the background and reports the
  file count or the failed archives.
- Libraries: `zip` (zip), `unrar-rs` with pure-Rust crypto (rar), `sevenz-rust2` (7z),
  `tar` + `flate2` + `zstd` (tar/tar.gz/tar.zst), and a small built-in ISO 9660 reader with
  Joliet names. Convert also offers tar.zst for archives.
- Tests: `cargo test -p dfe-vfs archive` covers zip, tar, tar.gz, tar.zst, 7z and ISO
  listing, reading, extraction, creation and edit round-trips (add, write, folder, rename,
  delete), traversal rejection, read-only refusal and failed writes leaving the original
  untouched. RAR builds and compiles against `unrar-rs`; it has no fixture archive in the
  repo, so try one real `.rar` by hand. Password-protected archives, drop-to-add and a
  creation-options dialog are not built yet.

### Files, next (v1)

- `crates/vfs/src/local.rs` - the Windows listing is one `FindFirstFileExW` pass with
  `FindExInfoBasic` and `FIND_FIRST_EX_LARGE_FETCH`: name, attributes, size and times come
  back per entry, so a folder no longer costs an extra stat per file. Reparse points keep
  the careful metadata path, and other platforms keep the std walk.
- Streamed listing - `local::list_streaming` hands a folder out in 512-entry batches with
  a callback that can stop the read. The explorer navigates lazily (`Tab::navigate_lazy`)
  and fills the listing from a worker thread, repainting at most every 100 ms; navigating
  away sets the cancel flag and bumps a generation so late batches never paint into the
  new folder. Archives, remote servers and the Recycle Bin keep their synchronous
  providers.
- `crates/core/src/rename.rs` - bulk rename planning: one pattern over a selection with
  `{name} {ext} {n} {date} {created} {parent}`, optional find/replace on the stem, padding,
  validation (invalid names, duplicate targets, existing files) and `order_moves`, which
  orders the moves and parks swaps/cycles on a temporary name.
- `components/bulk_rename.rs` - F2 on a multi-selection opens the pattern dialog with a
  live preview of every step (temporary hops marked) and Apply.
- Undo/redo - `dfe_vfs::organize::apply_moves`, `undo_last` and `net_pairs` keep one batch
  journal that follows hops to the net mapping, so swaps undo correctly. `Ctrl+Z` undoes
  the last batch and `Ctrl+Y` redoes it; the Organizer shares the same journal.
- Copy engine - `crates/vfs/src/transfer.rs` copies in parallel through `CopyFile2` with
  `COPY_FILE_RESTARTABLE` (an interrupted file keeps its partial target, so the next attempt
  resumes) and verifies every finished file by size. A copy journal (plan JSON + append-only
  done log in the app data folder) is written before the first byte, so a crash offers Resume
  or Discard on the next launch. Pasting onto existing names asks first
  (`components/conflict.rs`: Replace / Skip / Keep both, per item or for all). Per-disk
  thread tuning and full-content verify remain.
- Recycle Bin - `crates/vfs/src/recycle.rs` reads each drive's `$Recycle.Bin` `$R`/`$I`
  records directly (no shell round-trip), restores to the original path and purges.
- Folder sizes on demand - Details inspector and Properties > General offer Calculate for a
  folder; the walk runs on a background thread and the result is cached per path.
- Send to and drop in - the right-click menu lists the user's SendTo entries (folders get a
  copy, programs launch with the selection), and files dropped from Explorer, the desktop or
  a browser are copied into the open folder (`ExternalPaths`).
- Explorer menu - Settings toggles HKCU context-menu entries ("Open in RustEx"
  for folders, drives and folder backgrounds, `crates/vfs/src/shell.rs`). Windows has no
  supported way to make a third-party app the default file manager.
- Still planned for this row: `IFileOperation` and the shell undo history; Windows has no
  supported way to make a third-party app the default file manager.

### Organizer and Convert

- `crates/core/src/organize/` - the pure rules model and dry-run planner: conditions on a
  name substring, an extension list, kind (image/video/audio/document/archive/program/
  other), min/max size in MB and older/newer than N days (all ANDed, empty ones ignored);
  actions move to a folder, move into a folder built from a template
  (`{name} {ext} {kind} {year} {month} {day}`), rename by template, or Recycle Bin.
  Safety refuses invalid Windows names, reserved device names, templates that climb out
  of the organized folder, the source itself and every existing target; collisions inside
  one plan are refused too. A summary counts moves, renames, recycles, conflicts and bytes.
- `crates/vfs/src/organize.rs` - collects the folder's files, applies only the plan's
  ready steps (never overwriting; copy+delete fallback across volumes), and saves one undo
  journal (`organizer-undo.json`) with the inverse moves. Undo runs in reverse, keeps
  failed entries for a retry and reports Recycle Bin items that must be restored there.
- `components/organizer.rs` - modal rule editor (name, extensions, kind chips, size/age
  fields, action chips, destination/template), automatic preview on open, the full step
  list with refusals, warnings and unmatched files, Apply and Undo. Rules persist in
  `settings.json`. Opened from the folder context menu and the palette.
- `crates/vfs/src/convert/` - Convert targets per file: pictures (PNG, JPEG, WebP, BMP,
  GIF, ICO) and picture to PDF; tables (CSV, TSV, JSON, HTML, Markdown); documents
  (TXT, Markdown, HTML, PDF, DOCX, DOCX back to text, PDF page to PNG); archives (any
  browsable archive to ZIP, 7z or tar.gz); audio and video through `ffmpeg` when it is on
  PATH. Every conversion writes a numbered file next to the original through a `.part`
  temp, so nothing is overwritten and a failure or cancel leaves no partial output.
  ffmpeg runs as a helper process with a 10-minute timeout and a cancel flag that kills it.
- `components/convert.rs` - the Convert panel from the right-click menu and the palette:
  target chips grouped by family, Cancel while running and per-file results. The CLI
  `--convert --to <fmt> <file>...` converts without a window.
- Remaining polish (Step 24-25 extras): middle-click format ring, Shift+click remembered
  options, Status Center/dock progress, AVIF/JPEG XL/SVG/RAW picture inputs, XLSX/ODS
  tables, PDF to text, watcher auto-run for the organizer (off by default, not built).

### Search and quick search

- `crates/vfs/src/nameindex.rs` - one struct-of-arrays index per volume: names and paths
  live once in a UTF-8 arena, with offsets, a kind flag and a size per entry. A drive is
  read from the NTFS `$MFT` when the volume is readable (`mft::index_entries`, full flat
  records rather than the analyzer's trimmed tree) or by a parallel folder walk, then saved
  as one compact little-endian file under `name-index/` with an atomic write. A stored
  index is reused when the NTFS journal mark still matches (elevated); without volume access
  it is trusted and the folder watcher deletes it when the open folder changes.
- `crates/core/src/nameindex.rs` - pure scoring (`exact > prefix > word start > contains`,
  allocation-free so millions of names stay cheap), learned-pick and recency boosts, search
  kinds and the arithmetic evaluator behind `2+3*4` answers.
- `components/quick_search.rs` - the floating panel (`Ctrl+Shift+F`, and `Alt+Space`
  system-wide through `crates/vfs/src/hotkey.rs`, which registers the key on its own
  message-loop thread and falls back quietly when another app owns it). Drives
  are indexed lazily in the background with a live name count; every query runs off the UI
  thread with a generation token. Results cover the calculator, installed apps, quick
  access/drives/saved servers/Shelf bookmarks, Windows settings pages and file/folder names.
  Keyboard only: Up/Down, Enter opens, Ctrl+Enter reveals in a new tab, Esc closes. Opens
  feed `searchRecents` and `searchPicks` in `settings.json`, which raise future results.
- Remaining (Step 23): incremental USN delta application instead of a rebuild, and a web
  search fallback.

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
  treemap, sunburst, largest files, junk presets, snapshot save/diff, CSV and JSON export,
  sparse/compressed/extra-stream chips, and an admin offer only when a drive really cannot
  be read.
- `ScanNode` carries the descendant folder count and the modified time, written through
  the scan cache; old caches rebuild the folder count from their visible children.
- Sparse and compressed files and extra named `$DATA` streams are counted during the `$MFT`
  read (attribute flags plus the `$FILE_NAME` attributes) and written through the scan
  cache; the header shows them as chips when non-zero. They are counted, not listed per file.
- Opening is cache-first: the stored tree is served immediately (`read 480 ms` on `C:\`),
  then refreshed behind the view. A drive index younger than ten minutes is reused as-is;
  an older `$MFT` index also stays when the process is not elevated, because a walk is
  slower and skips protected folders. `Rescan` still forces a read.
- Scans are path-aware and generation-guarded (`disk_usage.rs`): a result only lands on the
  page when its root still matches the current path and no newer scan or cancel replaced it,
  so closing a tab or switching drives can never paint another folder's tree. The in-memory
  scan cache is served before the task spawns (instant cached revisit), `cancel_scan` clears
  the task, progress and scanning path, and `Rescan` is targeted: it drops only the current
  path's in-memory, folder and drive-index caches, cancels, then forces a read. The analyzer
  and storage views only render a tree whose root is the current path, and the drive selector
  navigates without leaving the analyzer (`navigate_keep_page`, which restarts the scan in
  `after_navigation`).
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
- `$MFT` answers any folder, not just a drive root: `scan_mft_subtree` reads the drive once
  and returns the folder as a subtree, so a huge folder costs seconds instead of a full walk.
  Only a process that can open the volume (administrator) takes this path; everyone else keeps
  the walk. The drive index is not written on the browsing path (that was measurably slower);
  the folder's own subtree result is still cached.
- The folder walk (the fallback when `$MFT` is not readable) no longer builds a path and name
  string for every file: rows are materialized only for the children that survive the cap, and
  the largest/oldest lists clone a path only when an entry qualifies. Measured on
  `C:\Users\` (1.63M files): 19.95 s -> 16.47 s in the optimized test build.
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
- Extended viewers (`components/preview_extended.rs`, `crates/vfs/src/preview_extra.rs`): CSV/TSV
  tables with automatic separator detection, `.eml` mail (MIME parts, encodings, attachments),
  hex dump with offsets and ASCII, archive contents through `list_archive_entries`, and
  `.docx` document text. Markdown and code previews follow RTL text direction, and the preview
  pane can sit on the right or at the bottom (`settings.preview_bottom`, Settings page).
- Still open: info card, text/image zoom and side-by-side compare viewers, and the on-disk
  thumbnail cache + LRU memory cache.

### Media Engine

- Built-in player page (`components/media.rs`, `app/media_engine.rs`) with its own sidebar entry
  and `--play <file>` launch flag. Double-clicking audio/video opens it by default; Properties
  has an OPENS WITH section (Kestrel Media Engine, Windows default, Choose another app) and the
  per-extension choice is stored in `settings.open_with`. Only audio and video count as media:
  `.ts` is sniffed for MPEG transport-stream packets, so TypeScript sources never enter the
  playlist or open in the player (`is_media_file` / `is_video_file`).
- Video and audio play through Windows Media Foundation MFPlay (`IMFPMediaPlayer`) into an owned
  popup window positioned over the page's video area (it stays above GPUI's swapchain and
  follows the host window); hardware decode comes from the platform pipeline.
- Controls: play/pause, ±5 s buttons, waveform scrubber (pure-Rust WAV parser + Media Foundation
  peaks fallback) with click-to-seek, playlist of sibling media files, volume/mute, cover art,
  resume position and recents.
- Media Engine settings panel inside the player: wheel seek step (default 5 s, choices 1/3/5/10/
  30 s), volume, subtitle on/off, size and ±100 ms delay, loop, autoplay, remember position,
  waveform toggle and PiP-on-top. Mouse wheel over the video seeks backward on wheel up and
  forward on wheel down by the configured step; clicking the video toggles play.
- Subtitles: sidecar `.srt`, `.vtt`, `.ass`/`.ssa` lookup next to the media file (same stem, then
  language suffix), parsed in `crates/vfs/src/subtitle.rs` and drawn under the video with the
  configured size/delay.
- Header buttons: Playlist on/off (remembered in `player.show_playlist`), Settings, Fullscreen
  (video only), PiP (toggles in/out; entering PiP leaves fullscreen) and Stop. Keyboard:
  space/enter play/pause, left/right seek, up/down volume (±10%, unmutes on up), `F` fullscreen,
  `P` PiP; `Esc` leaves fullscreen first.
- Fullscreen (PotPlayer-style): a topmost borderless host window covers the current monitor
  including the taskbar, so video fills the entire screen with no app chrome. Moving the pointer
  to the top or bottom edge reveals a dark overlay; it hides again when the pointer moves away
  (both show briefly when entering fullscreen). The top bar shows the Kestrel brand, format
  badge, filename, an explicit restore-to-window button and a close X (both leave fullscreen).
  The bottom bar has a thin one-line seek track with a white knob, a one-line yellow volume
  slider with speaker/mute, play/pause, Stop, previous/next, padded `HH:MM:SS / HH:MM:SS` time,
  mute and exit-fullscreen buttons. Seek and volume can be clicked or dragged, buttons activate
  on mouse-up with capture (no click-through when an overlay closes), the wheel still seeks, and
  Next/Prev keep fullscreen while switching tracks. Overlays are separate Win32 GDI windows
  owned by the media host so they draw above the video window; MFPlay is released after hiding
  the host window to avoid a fullscreen shutdown hang. Leaving fullscreen keeps the video host
  visible while restoring its owned-window style (no hide/show that could lose the video
  surface), repositions it over the page, and refreshes the picture for a few frames; an
  explicit visibility check also re-shows the host if it was hidden while its rect stayed the
  same.
- Picture-in-picture: borderless always-on-top popup at the bottom-right with a circular X close
  button (returns the video to the page; closes playback if another page is open), double-click or
  "Return to window" restores; the page shows a placeholder while PiP is active. The attached
  video window tracks the app window while it moves, resizes or minimizes via a fast Win32
  timer, so the preview never stays behind.
- Still open: DirectLook-style out-of-process helper for heavy previews (playback currently runs
  in-process), and thumbnail cache for the file list (the shared LRU/disk cache work above).
  Verified paths: MFPlay duration reads both `VT_I8` and `VT_UI8`, and the popup host is
  created as an owned `WS_POPUP` window after a `WS_CHILD` host was covered by GPUI.

### Uninstaller remaining

- Nothing on the v1 remaining list: Store/AppX/MSIX inventory, the game libraries, the
  holder-named leftover rows and the elevated retry all ship.
- Deeper uninstaller gaps (browser extensions, other-account apps, real icons, install dates,
  running detection, install monitoring, scheduled-task leftovers, digital signatures) are
  tracked under Not started — `UPGRADE_PLAN.md` section 6 Steps 1-5 and section 8.12 Step 36.
- Still worth testing: quarantine Restore/Delete on a real locked file.

## Not started

Missing features and reference gaps, with `UPGRADE_PLAN.md` step references.

### Prune reference gaps (section 6, section 8.12)
- **Uninstaller depth** - browser extensions (Chrome/Edge/Firefox manifests), per-user apps from
  other accounts, real icons from exe/lnk/MSI/Store packages, install dates - Steps 1, 3.
- **Running-app detection** - locked-exe share check and process match so a running app shows
  "running, close it first" - Step 2.
- **Install monitoring** - start before an installer, journal file/registry changes, remove
  exactly that later; export/import `.prunetraces` traces - Step 4.
- **Leftover scan hardening** - scheduled tasks scan/removal, per-value registry leftovers,
  unticked-by-default "possible" leftovers, user exclusions - Step 5.
- **Quarantine routing and limits** - route Junk Cleaner and duplicate delete through Quarantine,
  retention and size caps - Steps 6, 12.
- **Disk Map completion** - browsable alternate data streams per file, live progress tree,
  USN journal delta application - Step 7.
- **Incremental scan index** - apply USN journal deltas to the stored tree instead of rescanning;
  report which files were added or removed between scans (the reference's USN name-index path is
  Step 23; analyzer-side delta application is not scheduled yet).
- **Atomic cache + generic SWR** - temp+rename cache writes, shared `stale_while_revalidate`
  helper, persisted provisional sizes - Step 11.
- **Prune second-pass extras** - junk-files pattern scan, cookies to preserve, delete locked
  files on reboot, delete-now/shred/Recycle Bin modes, scheduled clean, tray quick clean, CLI,
  size units, Hunter, backup
  manager/restore point, startup icons/status/"Remove disabled",
  digital signatures, hidden programs, uninstall history/summary, Windows
  optional features/updates, i18n (40 languages) - section 8.12, Step 36.
  Shipped already: start with Windows, low-disk warning, update check, Windows tools
  launcher, opt-in Explorer context menu, system health score, CLI basics
  (`--version` / `--help`) and the restore-point action.

### File-manager reference gaps (sections 11, 12, 14)
- **Fast listing pipeline** - the Win32 `FindFirstFileExW` listing and streamed batches
  with cancel-on-navigate ship; read-ahead handover of the next folder remains - Step 13.
- **Copy engine v2** - shipped: parallel `CopyFile2` per file with byte progress and cancel,
  rename-on-same-volume moves, and size verification of every copied file (restartable
  partials). Remaining: `threads_for_kind` disk tuning, largest-first ordering, per-folder
  write locks, temp-and-swap replace, conflict list UI, synced job journal + resume,
  Quick/Full verify, shell fallback, parallel permanent delete - Step 14.
- **Undo/redo depth** - batches through the organizer journal undo and redo (`Ctrl+Z` /
  `Ctrl+Y`); the inverse of copy, move, Recycle Bin delete and single renames is not
  journaled yet - Step 15.
- **Bulk rename tokens** - in-place F2 multi-selection live mirroring, number/date/created/
  modified tokens, swap-safe plan + undo - Step 30 (the pattern dialog ships).
- **Views polish** - multi-column sort (Shift+click), automatic column widths, justified Photos
  rows with month headers, grouping by tag/property, full off-UI-thread
  preview reads - Steps 17, 28. Property columns, a column chooser and grouping by
  created/accessed/extension ship.
- **Tabs and panes polish** - drag reorder/cross-window snap bands, per-tab split panes,
  copy/move to the other pane shortcut, deep folder compare background job - Step 18.
- **Remote polish** - sorting/grouping by tag and Windows `desktop.ini` tags, OpenSSH agent keys
  for SFTP, WinINet/system proxy FTP, live validation against real FTP/SFTP/SMB hosts - Step 19.
- **Folder sizes on demand and disk usage refresh** - round-robin below-normal-priority workers,
  persisted provisional cache, struct-of-arrays tree, backwards-pass totals, logical + on-disk
  sizes, recursive squarified treemap, MFT path when elevated, duplicate tab - Step 20.
- **Shell integration and default file manager** - shipped: in-app right-click menu, Send to
  from the user's SendTo folder, drop from Explorer/desktop/browsers into the window, drag out
  to Explorer/desktop/other apps (`SHCreateDataObject` + `DoDragDrop`), opt-in HKCU Explorer
  menu entries, the tabbed Properties sheet and the native Explorer menu
  (`Show more options…` / `Shift F10`, `IContextMenu` + `TrackPopupMenu`). Remaining:
  `IFileOperation`, default-manager handover (`Win+E`, This PC, `/select,`, `shell:`) with
  restore on uninstall - Steps 21, 35.
- **Media engine and extended preview viewers (remaining)** - DirectLook-style helper process for
  heavy previews/media; info card, text/image zoom and compare viewers; LRU + on-disk thumbnail
  cache with cancelled loads on navigation; optional lyrics - Step 26.
- **Archive editing and creation (remaining)** - password-protected ZIP/7z/RAR, drop-to-add onto an
  archive, creation-options dialog, byte progress/cancel for archive jobs - Step 27.
- **Properties window and Windows property columns** - shipped: the tabbed Properties sheet
  (General/Shortcut/Compatibility/Security/Details/Digital signatures/Sharing/Customize/
  Hashes, lazy signatures and hashes) and the header column chooser with sort/group. Remaining:
  header "More columns" backed by the shell property system - Step 28.
- **Hash panel, diff, log viewer, Git column** - MD5/SHA-1/SHA-256/BLAKE3 hashing with
  progress/cancel, text/hex diff, log tail/follow view, Git status column and Pull/Push/Sync/
  Fetch/branch switch - Step 29.
- **Multi-rename tokens** - in-place F2 multi-selection live mirroring, number/date/created/
  modified tokens, swap-safe plan + undo - Step 30.
- **Folder tree, bookmarks bar, quick commands, aliases, address commands, open-with rules** -
  lazy folder-only sidebar tree, bookmarks with Netscape HTML import/export, quick commands/
  aliases/quick jump/history, address bar commands, per-extension Open-with rules - Step 31.
- **Theming and customization** - light/dark palettes with six accent colours ship; still
  open: theme folders (`theme.toml` + icon overrides), Freedesktop
  icon themes/theme market, toolbar layout editor, keymap editor, speed test/benchmark,
  HyperGlass backdrop - Step 32.
- **Background resident mode and fast start** - keep running after the last window closes
  (tray), start with Windows minimized, launch read-ahead/handover, CPU first frame while the
  GPU device creates. The opt-in update check ships (weekly GitHub check with an in-app
  install prompt); the "What's new" splash remains - Step 33.
- **Localization (i18n)** - locale catalog, system language detection, plural/RTL handling
  (49 languages in the reference) - Step 34.
- **Optional ecosystem / shell experiments** - window switcher, screen snip + OCR, Dock/Start/
  taskbar/desktop shell mode with guard, tray host, jump lists, HyperIsland/Dock widgets,
  add-ons store/download manager, control centre toggles, taskbar progress - Step 35.
- **Richer visualizations** - treemap drill-down, animated sunburst and motion polish - no step
  yet (candidate beyond Step 35).

## Reference research (2026-12-18)

Both reference trees were re-checked on 2026-12-18: `_ref/disk-analyzer` (Prune) and
`_ref/file-manager` (rustyfiles). Shipped slices stay listed under Shipping above (tabs, panes,
views, preview pane, tags, Shelf, responsive shell and tooltips, remote locations, Nearby Send,
archive VFS, storage tools, uninstaller v1, junk cleaner). Open Prune gaps are tracked in
`UPGRADE_PLAN.md` section 6 (Steps 1-7, 11-12) and section 8.12 (Step 36); the file-manager
second pass is in section 11.4 and section 14 (Steps 23-36). First-pass internals remain in
sections 9-12.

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
- Tabs and sessions: two tabs on Disk Analyzer and Explorer, then close either tab - the
  remaining tab's title and page are the right ones; pin a tab and confirm the active tab and
  page stay put; close other tabs with two tabs on the same folder keeps the clicked one.
- Analyzer scan state: navigate away from a scanning folder and back (no stale tree), revisit a
  scanned folder from memory and from disk (instant), click Rescan (fresh read, progress shown
  only for the current path), and click a drive pill in the sidebar while on the analyzer
  (stays on the analyzer page).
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


