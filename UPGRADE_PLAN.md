# UPGRADE PLAN
alone; the `_ref` clones are only needed while verifying a detail and can be deleted once this
document is trusted.

Rule from the owner: **implement everything in Rust**, guided by `rust-best-practices`
(small cohesive modules, borrow before cloning, explicit errors, tests as documentation).

---

## 1. What the reference app is

The disk-space reference app is a Windows 10/11 disk-space toolkit:

- **3.x (shipped):** Electron shell + Express backend (Node) + React frontend, with the NTFS
  reader and cleaner engine written in JavaScript.
- **4.0 (in progress):** a native rewrite in `native/` - Rust, GPUI-style UI
  (`app`), engine (`core`), CLI (`cli`). So far the core contains the
  **Applications** engine (`src/programs/*`, 24 modules); the rest still lives in the JS backend.

Product surface (README): Applications/uninstaller, Disk Map, Deep Clean, Drive health,
Startup, Duplicates, Quarantine, 40 languages, dashboard.

Where the behavior lives, for anyone re-checking a detail:

| Area | Reference location |
| --- | --- |
| Disk Map (NTFS) | `backend/src/lib/ntfs/` (bootSector, runlist, record, buildTree, scanVolume, mftJob, mftWorker, mftWorkerRun, driveOutput) |
| Tree folding / budgets | `backend/src/lib/foldFiles.js`, `ntfs/buildTree.js` |
| Caching | `backend/src/lib/staleWhileRevalidate.js`, `snapshotStore.js`, `memoizeAsync.js`, `liveTree.js` |
| Deep Clean rules | `backend/src/lib/cleanerRules.js`, `backend/src/data/cleaners.json`, `cleanerActions/*` |
| Cleanup safety | `backend/src/lib/cleanGuards.js`, `services/pathGuard.js` |
| Clean jobs / elevation | `cleanJobRunner.js`, `cleanWorker.js`, `cleanWorkerHost.js`, `elevatedCleanWorker.js` |
| Startup | `backend/src/services/startup*.js` (items, approved, toggle, icons, details, actions, system toggle) |
| Drive health | `backend/src/services/diskHealth.js`, `nvmeSmart.js`, `lib/nvme/smartLog.js` |
| Quarantine | `backend/src/services/quarantine*.js` |
| Uninstaller engine (Rust) | the native core `programs` module |
| UI flows | `frontend/src/components/*` (LeftoverReview, BatchUninstallModal, CleanWarningDialog, DeepClean, DiskMap, DiskScanProgress, DrivePicker, ForcedUninstallDialog, HunterDialog, InstallMonitorDialog, JunkFilesDialog, ...) |

---

## 2. Feature inventory

Legend for "Ours": ✅ done, ◐ partial, ✗ missing.

### Applications / uninstaller

| Feature | How the reference does it | Ours |
| --- | --- | --- |
| Inventory from registry | Both Uninstall keys (HKLM/HKCU, 32/64-bit views), plus per-user from every account (`programs/registry.rs`, `accounts.rs`) | ✅ both views, machine and user; other accounts ✗ |
| Microsoft Store / AppX apps | PowerShell package inventory, package folders measured (`programs/store.rs`, `package_icons.rs`) | ✅ PowerShell package inventory, manifest display names, `Remove-AppxPackage` |
| Chocolatey packages | `choco list` style inventory merged into the same model (`programs/chocolatey.rs`) | ✅ Chocolatey folder + `.nuspec` + registry scan |
| Browser extensions | Chrome/Edge/Firefox extension manifests as removable entries (`programs/extensions.rs`) | ✗ |
| Unregistered folders | "Program Files" folders nothing registered claims, offered as removable (`programs/unregistered.rs`) | ✅ `unregistered_apps` with executable probe |
| Dedupe & merge | Same app from several sources merged into one row (`programs/collate.rs`) | ✅ `merge_duplicates` across registry, Store, Chocolatey and unregistered rows |
| Measured sizes | Install folder walked and summed, cached on disk (`programs/sizes.rs`, `folder_sizes.rs`, `walk.rs`) | ✅ `measure_app_sizes` walks install folders and caches sizes on disk |
| Versions / install dates | Normalized and displayed (`programs/versions.rs`, `dates.rs`) | ◐ version only |
| Real icons | Extracted from exe/lnk/package (`programs/icons.rs`) | ✗ (letter badges) |
| Running detection | Locks or processes show "running, close it first" (`programs/running.rs`) | ◐ uninstall command execution only |
| Protection rules | Windows components and other programs' folders are never offered (`programs/protection.rs`) | ✅ `crates/vfs/src/protection.rs` (`protected_reason`) |
| Broken entries | Flagged, force-removable (`Broken` badge) | ✅ |
| Uninstall execution | Vendor command, silent flags, answer the wizard, elevate when asked (740), **wait for it to finish** | ✅ runs command, waits, elevates |
| Install monitoring | Record what an installer changed so a later uninstall removes exactly that (`InstallMonitorDialog`) | ✗ |
| Leftover scan | Files, registry keys and scheduled tasks after uninstall, graded certain/likely/possible (`scan_leftovers`) | ◐ files + registry, confidence score; scheduled tasks ✗ |
| Leftover review modal | Unticked by default for "possible", delete selected, quarantine | ◐ checked by default, delete through Quarantine |
| Quarantine + undo | Batch folder with manifest; restore files and exported registry keys together (`quarantine.js`) | ✅ `crates/vfs/src/quarantine.rs`: batches with Restore and Delete, shown on the Uninstaller page; junk clean does not route through it yet |
| Batch uninstall | Queue several, one review at the end (`BatchUninstallModal`) | ✅

### Disk Map / Disk Analyzer

| Feature | How the reference does it | Ours |
| --- | --- | --- |
| NTFS `$MFT` scan | Raw volume read, runlist, records, fixups (`ntfs/scanVolume.js`) | ✅ Rust `crates/vfs/src/mft.rs` |
| Parallel / chunked IO | 4 MB sequential chunks; parsing in worker threads | ✅ 32 MB chunks, rayon parse, reader thread |
| Logical **and** allocated size | `$DATA` real size and runlist allocation per file | ✅ real size from `$DATA`, allocated size from runlists (`ScanNode.allocated`) |
| Alternate data streams / index allocation | Summed separately for honest totals | ✗ |
| `$Bitmap` ground truth | Record 6 read to compare used space against the volume | ✅ `volume_used` from record 6 |
| Extension records | `$ATTRIBUTE_LIST` split `$DATA` merged by base record | ✅ merged into the base record |
| Hard links | Counted once per record, extra names reported | ◐ counted once (tree by record) |
| Sparse/compressed | Flagged and reported | ✗ |
| Exclusions | User's folders/extensions honored, omissions reported (`diskExclusions.js`) | ✗ |
| Tree folding | Per-folder file cap + byte budget + size floor so a huge drive fits memory (`foldFiles.js`) | ◐ child cap 128 per folder |
| Live progress tree | Depth-limited partial tree while the walk runs (`liveTree.js`) | ✗ |
| Saved scans / compare | Snapshot of a scan, later diffed (`HistoryView`, `compareScans.js`) | ✅ snapshot save + diff (folder sizes)
| Search / export / largest files | In-tree search, CSV/JSON export, largest-files view | ◐ in-card filter (`Ctrl F`), largest files, CSV export; JSON export ✗ | Elevated worker | Scan in an elevated worker process, results via NDJSON file (string limit!) | ✅ short-lived `--mft-helper` process hands the tree back through a JSON file; the window never restarts |
| Treemap + sunburst | Frontend rendering | ✅ both

### Deep Clean (Junk Cleaner)

| Feature | Reference | Ours |
| --- | --- | --- |
| Data-driven rules | `cleaners.json`: 129 rules / 44 categories, each normalized to an `actions` array | ✅ `cleaners.json`: 47 rules / 6 groups, each with an `actions` array
| Action types | delete, shell, sqlite.vacuum, winreg, json, cookie, chrome.*, mozilla.*, deepscan, wipe-free-space | ✅ all, each with scan and execute halves
| Preview sizes | Per-rule measured size, locked/held counts, accessibility | ✅ per-rule size, locked/denied counts, admin badge
| Per-software presence | Rules for software you don't have are hidden | ✅ `requires` path/glob or registry probes
| User rules / imports | Custom locations + BleachBit import | ✅ custom locations (`clean_rules.json`) + BleachBit XML import (library APIs)
| Safety guards | ~30 default protected paths, 24 h age guard, user exclusions added not replacing | ✅ 31 protected paths + user folders/roots + user exclusions; 24 h age guard omitted by request
| Elevation | Elevated clean worker, per-job | ✅ `--clean-worker` helper per job, guards handed over in the job file
| Progress | Job runner with per-rule progress and cancel | ✅ per-rule progress/current rule, cancel between rules
| Recycle bin / free-space wipe | Separate actions | ✅ Recycle Bin row + `--clean-wipe` free-space wipe button

### Startup

| Feature | Reference | Ours |
| --- | --- | --- |
| Run/RunOnce keys (HKLM/HKCU, 32/64) | ✅ | ✅
| Policy Run key | ✅ | ✅
| Startup folders | ✅ | ✅
| Scheduled tasks | ✅ (filtered to non-Microsoft) | ✅
| Automatic services | ✅ (filtered) | ✅
| Store startup tasks | ✅ | ✅
| Enable/disable | `StartupApproved` registry writes, Task Manager compatible | ✅ same writes
| Read-only entries | Note where to switch them instead | ✅ note instead of a dead toggle

### Drive health

| Feature | Reference | Ours |
| --- | --- | --- |
| Disk identity/health | `Get-PhysicalDisk` unelevated | ✅ `Get-PhysicalDisk` unelevated: model, media/bus type, size and the Windows health verdict |
| Wear, temperature, power-on hours | `Get-StorageReliabilityCounter` elevated | ✅ `Read as administrator` runs a short-lived `--health-helper <out.json>` helper with one UAC prompt; counters stay null when a drive does not report them and the window stays on the card |
| NVMe SMART log | Direct log page read unelevated | ✅ log page 0x02 read directly (`CreateFileW` access 0 + `DeviceIoControl` 0x002D1400): wear, temperature, power-on hours, available spare, power cycles, unsafe shutdowns, media errors and the critical-warning flag; SMART wins over Windows numbers, and life remaining comes only from a real wear reading |

### Cross-cutting

| Feature | Reference | Ours |
| --- | --- | --- |
| Snapshot cache (stale-while-revalidate) | Yes, atomic JSON snapshots | ✅ any stored index serves at once, refreshed behind the view, 10 min drive window |
| Live tree during scan | Yes | ✗ |
| Quarantine (undo removals) | Yes | ✅ batches with Restore and Delete |
| Duplicates | Yes | ✅ three passes (size, 64 KB head hash, full hash up to 64 MB) + Recycle Bin delete |
| i18n (40 languages) | Yes | ✗ English only |
| Dashboard | Yes | ✅ default launch page: drives, junk total, biggest apps, drive health |

---

## 3. How the Disk Map is fast

The whole speed story is **sequential IO of one table** instead of a per-entry directory walk.

Step by step (`backend/src/lib/ntfs/`):

1. **Boot sector** (`bootSector.js`): open `\\.\C:` (admin only), read 512 bytes: bytes/sector,
   sectors/cluster, cluster size, `$MFT` start cluster, total sectors.
2. **`$MFT` runlist** (`scanVolume.js` → `readMftRunlist`): read MFT record 0, find its unnamed
   `$DATA` attribute, decode the runlist (`runlist.js`) into (start cluster, count) extents.
3. **Stream the extents in 4 MB chunks** into one reusable buffer. The MFT is one mostly
   contiguous region, so this is a handful of large sequential reads - the single biggest reason
   it is fast. A directory walk instead does hundreds of thousands of scattered metadata lookups.
4. **Per record** (`record.js`): apply update-sequence fixups, walk attributes: `$FILE_NAME`
   (parent record, name, namespace, timestamps), `$DATA` (real size, allocated size from the
   runlist), `$INDEX_ALLOCATION`. Records are parsed one at a time; only the parsed summary is
   kept, never the raw bytes.
5. **Extension records**: a file whose `$DATA` lives in an `$ATTRIBUTE_LIST` extension is merged
   into its base record afterwards: size = max fragment (each fragment reports the whole file),
   allocation = sum (each maps disjoint clusters).
6. **Sparse runs** are skipped but the record counter advances, keeping parent links correct.
7. **Build the tree** (`buildTree.js`): link each record to its parent in one pass
   (`childrenOf` map), then sum sizes upward once. Never walk parent pointers per file (quadratic
   on 800k records).
8. **Survive bad data**: depth bound for parent cycles; an "Unknown (orphaned entries)" bucket so
   bytes can never silently vanish; exclusions kept as marked placeholders.
9. **Bound memory**: keep each folder's N largest files, fold the rest into one block carrying
   size/count/type breakdown; when even that is too big, search a size floor so the serialized
   tree fits a byte budget. Totals stay exact - only individual nodes are folded.
10. **Honest stats**: logical vs allocated totals, hard-link notes, excluded items, folded counts,
    `$Bitmap` used-space comparison, `mftComplete`.
11. **Worker model**: the MFT read runs in an elevated worker process; results are written as
    **newline-delimited JSON, one drive per line** (`mftWorkerRun.js`) because one giant JSON
    string can exceed V8's ~512 MB string limit.

Our implementation (`crates/vfs/src/mft.rs`) already follows 1-4, 6, 7 partly, with 32 MB
chunks, rayon record parsing and a reader thread overlapping IO with parsing. Measured on this
machine: whole `C:` in ~1.3-3 s (disk-cache dependent); `F:` (HDD, 2M files) 33 s vs WizTree's 39 s.

What is left from the reference: alternate streams and sparse/compressed flags, exclusions,
byte-budget folding, live progress, and JSON export.

---

## 4. How the caching works

`snapshotStore.js` + `staleWhileRevalidate.js`:

- **Snapshot store**: versioned JSON beside settings, written atomically (temp file + rename), best
  effort - a corrupt file is simply "no snapshot".
- **SWR**: the first call returns last launch's snapshot immediately and refreshes in the
  background; later calls get the fresh value. Past the TTL a call still never waits - it returns
  what it has and refreshes behind it.
- **Single flight**: concurrent callers share one in-flight computation.
- **Accept predicate**: a failed or empty refresh never replaces a good cached value.
- **Live tree**: a second, bounded, depth-limited tree fed during the walk so the UI shows
  progress instead of nothing.

Our `crates/vfs/src/cache.rs` uses the NTFS USN journal to decide freshness, with a 5-minute TTL
grace. The reference's SWR model is a better fit for everything that is not a full volume scan
(icons, app lists, junk sizes): always answer instantly from the last snapshot, refresh quietly.
Adopt it for those, and keep the journal check for the MFT scan.

---

## 5. Modal flows (step by step)

### Uninstall / leftover review

1. Row **Uninstall** → `uninstall_ids` resolves the vendor command.
2. Elevated command (740 error) → `run_elevated`, **wait for the uninstaller to exit**.
3. Refresh the app list.
4. **Leftover review modal** opens for that app (`LeftoverReview`):
   - app identity + uninstall command,
   - leftovers grouped (files, registry keys, scheduled tasks) with size and confidence
     (certain / likely / possible) - possible ones start unticked,
   - Select all / none, per-row toggle, "held by" process names,
   - **Delete selected** (registry needs a second confirm click) or **Skip**,
   - removals go to **Quarantine**, so a single Undo restores them.
5. Batch uninstall: queue several, one review at the end (`BatchUninstallModal`).
6. Forced uninstall (`ForcedUninstallDialog`) when the vendor uninstaller is missing/broken:
   two-step confirm, deletes app folder + high-confidence registry keys.

### Deep Clean

1. Open Deep Clean → rules load → **scan** every rule (preview sizes only; nothing is touched).
2. Rule rows grouped by category, showing measured size, "loses data" badges, locked counts.
3. Select rules → **Clean** → `CleanWarningDialog` if a rule loses data.
4. Job runner → worker host → elevated worker when needed → per-action execute
   (`delete`, `shell`, `sqlite.vacuum`, `winreg`, ...), with guards (protected paths, 24 h age).
5. Progress + cancel; freed total reported; recycle-bin option.

### Startup

1. Load entries from all seven sources, grouped by location.
2. Toggle an entry → `StartupApproved` write (same mechanism Task Manager uses).
3. Entries the app cannot toggle show a note with where to switch them.

---

## 6. Rust upgrade plan for Disk File Explorer

Each step is one commit slice, newest first only as a suggestion. Rust guidelines from
`rust-best-practices`: small cohesive modules (one feature per file, `impl ExplorerApp` blocks),
borrow before cloning (`&str` over `String` in helpers), explicit error types (`thiserror` in vfs,
`Result` over silent `false`), bounded data structures, and tests next to the logic.

### Step 1 - Uninstaller inventory completeness ✅ mostly
- ✅ Store apps (PowerShell package inventory + manifest names), Chocolatey packages,
  unregistered "Program Files" folders, merge duplicates across sources.
- ✅ `apps.rs` keeps registry, Store, Chocolatey, unregistered and merge helpers together.
- Still open: browser extensions, per-user entries from other accounts, split into smaller files.

### Step 2 - Measured sizes, running detection, protection ✅ mostly
- ✅ `crates/vfs/src/folder_cache.rs`: folder-size cache.
- ✅ `crates/vfs/src/protection.rs`: Windows components stay protected; measurement excludes them.
- ✅ Measured install-folder sizes cached on disk (`measure_app_sizes`), shown in rows.
- Still open: `running.rs` locked-exe share check.

### Step 3 - Icons and metadata ◐ partial
- Versions from the registry ship.
- Still open: real icons from exe/lnk, install dates.

### Step 4 - Install monitoring
- Start a monitor before launching an installer: record file/registry changes to a journal file;
  a later uninstall removes exactly that.

### Step 5 - Leftover scan hardening ◐ partial
- ✅ Confidence grading ships.
- Still open: scheduled tasks, per-value registry leftovers, unticked-by-default for "possible".

### Step 6 - Quarantine and undo ✅ mostly
- ✅ `crates/vfs/src/quarantine.rs`: batch dir + manifest, rename of files, registry export
  before delete, Restore and Delete on the Uninstaller page.
- Still open: junk clean also routing through Quarantine, retention and size caps.

### Step 7 - Disk Map completion ◐ mostly
- ✅ Allocated sizes from runlists, `$Bitmap` used-space cross-check, extension records,
  snapshot save/diff, in-card filter, CSV export.
- Still open: alternate streams, exclusions honored and reported, byte-budget folding,
  live progress tree, JSON export.

### Step 8 - Deep Clean rule engine ✅
- `crates/vfs/src/clean/` with a serde-free rule model (or add serde - already in workspace),
  action enum `Delete/Shell/SqliteVacuum/Registry/Json/Cookie/...`, `scan(rule)` and
  `execute(rule)` split.
- Rule data file; guards module (protected paths, age guard, user exclusions).
- Elevated worker process for the clean job, NDJSON results.
- Junk Cleaner page reads rules, scans, shows sizes, cleans selected.

### Step 9 - Startup completion ✅
- ✅ Policy Run key, scheduled tasks, automatic services, Store startup tasks.
- ✅ Toggle through `StartupApproved`; read-only entries get a note.

### Step 10 - Drive health
- ✅ `Get-PhysicalDisk` identity + Windows health verdict (no elevation).
- ✅ Elevated reliability counters (wear, temperature, hours) through a short-lived
  `--health-helper` process, with honest nulls.
- ✅ NVMe SMART log page 0x02 read directly unelevated; SMART wins over Windows numbers.
- ✅ Card fields: life-remaining bar, wear/temperature/hours badges, SMART/Windows source
  label, critical Warning badge, available spare, power cycles, unsafe shutdowns and
  media errors.

### Step 11 - Snapshot/SWR caching ◐ partial
- ✅ Folder-size cache on disk (`folder_cache.rs`), scan index serve-first with refresh.
- Still open: atomic temp+rename cache writes, generic `stale_while_revalidate` helper.

### Step 12 - Duplicates and dashboard ✅
- ✅ Duplicates: three passes (size, 64 KB head hash, full hash), grouped in Storage tools,
  extra copies to the Recycle Bin.
- ✅ Dashboard is the default launch page: drives, junk total, biggest apps, drive health.
- Still open: quarantine-backed duplicate delete.

### Porting rules
- One feature per module; free helpers move with their module (`AGENTS.md`).
- No `unwrap` on IO in UI paths; vfs returns `Result` with context.
- Bounded structures by construction (heaps with caps, `u32` child indices).
- Every parser gets a synthetic-data unit test - the MFT/registry/SQLite parsers are exactly where
  fixtures pay off.
- Keep comparing against `_ref/disk-analyzer` while porting; delete the clone when a feature is done.

---

## 7. Reference notes worth keeping

- Worker process for elevated/untrusted work; **NDJSON** to avoid one huge JSON string.
- Atomic writes everywhere (temp + rename) for anything cached.
- "Honest numbers": never show a fabricated 0 B; say why something is unknown.
- Guards before deleting: protected-path list, age guard, user exclusions additive.
- Quarantine-first deletion, undo as a first-class feature.
- Tests: the reference has 6,000+ automated tests; its own README calls them the trust mechanism.

---

## 8. Verified internals (line-by-line pass)

Everything below was read from the source, so the `_ref` clone can be deleted once this
document is trusted. File paths are relative to `_ref/disk-analyzer`.

### 8.1 The MFT reader (`backend/src/lib/ntfs`)

**Raw volume reads (`mftWorker.js`).** Volume handles are stricter than files: reads must be
whole sectors at aligned offsets, and a short read is normal. The reader aligns the requested
window, loops until it is full, and copies out the asked-for slice. A zero-byte read (end of
volume) **throws** instead of returning a half-filled buffer that would parse as empty records.

**One elevated job for many drives (`mftJob.js`).** Each elevated process is its own UAC
prompt, so C: and D: are read in one job. A drive that fails (FAT32 stick, locked volume) becomes
`{ driveLetter, error }` for that drive only. Results can stream out per drive (`onDrive`) so two
drives' trees are never held at once. `openVolume` is injected, so everything except the raw
handle is tested against synthetic volumes.

**Record parsing (`record.js`).**
- Fixups are applied **in place and validated**: a sector tail that does not carry the expected
  check value means a torn write; the record is dropped. Parsing on regardless yields realistic
  names and sizes that are simply wrong.
- `$ATTRIBUTE_LIST` extension records are real: the base record has a non-zero base reference at
  `0x20`. Measured before this was handled: 99,660 files had no `$DATA` in their base record and
  the extension records held 290 GB.
- Parent reference: low 48 bits are the record number, high 16 are the sequence number.
- `$FILE_NAME` layout was verified against a real volume: parent at 0x00, times from 0x08,
  allocated 0x28, real 0x30, flags 0x38, name length 0x40, namespace 0x41, UTF-16 name 0x42.
  (Reading it 16 bytes off passed every synthetic test - both halves encoded the same mistake.)
- Namespace: never prefer the DOS 8.3 alias over the real name.
- Modified time comes from `$STANDARD_INFORMATION`, read as two `u32` halves (millions of calls,
  no BigInt), with a plausibility window (1980..2100) so a corrupt record shows a dash, not 1601.
- Logical size: unnamed `$DATA` only (named streams are not part of a file's size), and only the
  fragment at VCN 0 carries the whole file's size.
- Allocated size: **from the runlist**, never the attribute header's allocated field - that field
  counts holes of sparse/compressed streams (once produced 1270 GB on a 952.9 GB volume). Streams
  and folder index allocation are summed separately.
- Hard links: the header's link count (`0x12`); a file is one entry with several names, counted once.

**Runlist (`runlist.js`).** Header byte packs length-bytes (low nibble) and offset-bytes (high
nibble). Offsets are **signed deltas** from the previous run. A run with zero offset bytes is
sparse: it does not move the running LCN. Truncated lists return what was read instead of throwing.

**Tree building (`buildTree.js`).**
- Children are linked to parents in one pass, then sizes are summed upward once - never walking
  parent pointers per file (quadratic on 800k records).
- Must terminate on malformed input: parent cycles exist in corrupt MFTs; the walk is depth-bounded.
- Bytes never silently vanish: entries whose parent is missing (normal on a live volume read over
  several seconds) or in a cycle go into a visible "Unknown (orphaned entries)" bucket.
- Exclusions (user's folders/extensions) are kept as marked empty placeholders and reported.
- `maxDepth` bounds only the shape; totals still descend to the leaves.

**Bounding memory (`foldFiles.js`).**
- Directories are always kept; files are folded. 200 largest files per folder stay as nodes,
  the rest become one `folded` block with count/size/allocation and a per-extension breakdown
  (written when a fold has ≥ 8 files). Totals stay exact.
- A fold of fewer than 3 files is not made - it would cost as much as it saves.
- The serialized tree has a 280 MB byte budget (well below V8's ~512 MB string limit). When the
  budget cannot be met, `FoldPlanner` searches for a size floor: files smaller than the floor are
  folded too. Estimated node costs: folder 165 B, file 115 B, fold 90 B.
- The largest-files list stays exact: a file in the global top N is in its folder's top N.

**Honest stats.** The scan reports records read, extension-completed records, records skipped,
logical total, allocated total split into file/stream/index, sparse-or-compressed count,
hard-linked files and extra names, excluded items and bytes, folded files and bytes, the volume's
own `$Bitmap` used space as ground truth, and whether the MFT runlist covered the whole table.

### 8.2 Caching (`staleWhileRevalidate.js`, `snapshotStore.js`, `liveTree.js`)

- **Snapshot store**: versioned JSON (`{ version, at, value }`) beside settings.json; written to a
  temp file and renamed (a crash leaves the previous snapshot, never half of one); unreadable or
  corrupt means "no snapshot"; no path means it keeps nothing (tests unchanged).
- **Stale-while-revalidate factory**: the first call of a process returns last launch's snapshot
  at once and starts the real computation behind it; later calls get the fresh value. Once
  something is held, a call never waits: past the TTL it returns what it has and refreshes.
- **Single flight**: concurrent callers share one in-flight computation.
- **Accept predicate**: a failed or unwanted refresh never replaces a good cached value (an empty
  Store scan must not erase 80 icons). With nothing held, a rejection reaches the caller.
- **Live tree**: a second, small tree fed by the same per-file events during a long walk -
  depth-limited (default 2), top 60 children per folder, the rest folded into one counted block,
  marked `partial`. The UI has something true to show for minutes-long scans.

### 8.3 The Rust Applications engine (`_ref/disk-analyzer/native/crates/core/src/programs`)

The complete module map (this is the part of the reference that is already Rust - the best style
reference for our own engine):

| Module | Job |
| --- | --- |
| `registry.rs` | The three Uninstall hives (HKLM 64, HKLM 32 WOW6432Node, HKCU); `is_listed` rules; raw entries → `Program` |
| `accounts.rs` | Other people's accounts: per-user uninstall entries for every profile |
| `store.rs` | Microsoft Store/AppX packages from manifests (friendly names, publishers, arch) |
| `chocolatey.rs` | Chocolatey's own folder + `.nuspec` parsing + registry snapshot |
| `extensions.rs` | Browser extensions from Chrome/Edge/Firefox profiles (`profiles.ini`) |
| `unregistered.rs` | Program Files folders nothing registered claims, with in-use/MSI heuristics |
| `windows_items.rs` | Windows optional features and installed updates as rows |
| `launchers.rs` | Steam app manifests, library paths, game launchers |
| `sizes.rs` | Size plan: folder jobs, Steam/launcher aware, outcomes |
| `folder_sizes.rs` | Persisted measured sizes: fresh 24 h, usable 30 days, exclusions by key |
| `walk.rs` | Bounded folder measurement (`max_entries`, `Duration` budget), executable probing |
| `versions.rs` | Main-executable discovery and file versions when the registry has none |
| `dates.rs` | Install dates from registry value or file times when not declared |
| `icons.rs` | Real row icons (exe/lnk/Store/extension), type icons, product families |
| `package_icons.rs` | Store-app and extension icons, raster decoding |
| `signatures.rs` | Authenticode status of the program's own files |
| `running.rs` | Process path listing to know what is running |
| `protection.rs` | Never-remove rules (OS components, protected paths) |
| `hidden.rs` | Programs the person hid from the list |
| `paths.rs` | Parsing uninstaller command lines into executable + arguments |
| `collate.rs` | Locale-aware, natural text ordering for the table |
| `view.rs` | Filter, search, sort, recently installed |
| `loader.rs` | Staged merge of answers arriving at different times |

Design lesson: the list is assembled from many partial answers (sizes, versions, dates, signatures,
icons) that arrive asynchronously; `loader.rs` merges them into rows instead of blocking one big
query.

### 8.4 Uninstall and leftover flow (UI)

`LeftoverReview.jsx`:

- Leftovers are grouped by kind (files, registry keys, scheduled tasks). Each group can be `ok` or
  failed; failed groups are named.
- Rows are **tiered**: certain / likely / possible. The `possible` tier is collapsed by default
  and deliberately has **no select-all** - it is the tier that exists to be looked at.
- Bulk select is offered per tier (not for `possible`).
- The header states: total items, selected count and selected bytes, how many protected items were
  withheld, how many were excluded by the user's settings, and whether the search was truncated.
- Destination copy differs for quarantine vs permanent deletion; with no items the modal says it
  is clean and offers Done.
- `BatchUninstallModal.jsx`: queues several uninstalls, shows a stall warning after 30 s
  (`STALL_MS`) with a Stop button, and an outcome tone per batch.

### 8.5 Deep Clean and its workers

- Rules are data (`cleaners.json`), each normalized to an `actions` array; new action types are a
  new dispatch case, never a data migration of every rule.
- Every action has a **scan** (size only, touches nothing) and an **execute** half; the UI always
  previews measured sizes first.
- Actions in use: delete (glob-aware), shell, sqlite.vacuum, winreg, json, cookie,
  chrome.autofill / keywords / history, mozilla.url.history / favicons, deepscan, wipe free space.
- Rules for software that is not installed are hidden, so the list is short and honest.
- The job runs on a worker thread (`cleanWorkerHost.js`) with rule and progress messages
  streamed back. Cancelling a scan ends the thread at once; cancelling a clean lets the current
  rule finish (a batch half-moved into quarantine is worse than a finished one) with a 30 s
  grace timer as the backstop. The thread is always terminated afterwards.
- The elevated worker (`elevatedCleanWorker.js`) is deliberately thin: it runs the same
  `executeRules` for the rules a normal scan already marked inaccessible. Guards are computed by
  the unelevated parent and handed over in a file - `Start-Process -Verb RunAs` does not inherit
  the environment, and re-deriving guards elevated would be the one place they could drift from
  what the confirm screen promised. Its output is always written to a file: the parent cannot see
  an elevated process's stderr.

### 8.6 Startup

- Seven sources: Run, RunOnce in HKLM/HKCU (both views), policy `Run`, both Startup folders,
  scheduled tasks (non-Microsoft filtered), automatic services (non-system32 filtered), and Store
  startup tasks.
- Enabled/disabled is not the Run key: Windows records the decision in
  `Explorer\StartupApproved\{Run, Run32, StartupFolder}` as a 12-byte REG_BINARY per entry; the
  **low bit of the first byte** is the flag (even = enabled, odd = disabled). No value = enabled.
  A list reading only Run keys calls disabled entries "running at sign-in".
- The decision lives in three different keys by entry type, and per hive - looking in the wrong
  one silently reads "enabled". RunOnce and policy entries have no StartupApproved decision at all.
- Only StartupApproved is writable by the app; scheduled tasks, services and Store tasks are shown
  with a note about where to switch them.
- Details: publisher/signature and whether the target is already running; icons are cached.

### 8.7 Drive health

- `Get-PhysicalDisk` works unelevated: model, media/bus type, size, Windows' HealthStatus.
- `Get-StorageReliabilityCounter` is admin-only: wear, temperature, power-on hours, uncorrected
  read/write errors. It is wrapped in its own try/catch inside the script, so an unelevated query
  still returns identity plus a health verdict with null counters.
- The NVMe SMART/health log page is read directly from the drive (unelevated) as enrichment.
- `lifeRemainingPercent` is only derived from a real wear reading; otherwise the UI shows the real
  HealthStatus. Never invent an SSD life number.

### 8.8 Quarantine

- API: `quarantineAndDelete({ programName, files, registryKeys, deleteLockedFilesOnRestart })`,
  `quarantineFileEdit`, `listQuarantineBatches`, `restoreQuarantine(batchDir)`,
  `deletePermanently(batchDir)`, `emptyQuarantine`.
- Files are **renamed** into the batch (atomic; no window with a copy in both places), registry
  keys are exported **before** anything is deleted, and the batch keeps a manifest of exactly what
  was taken. Restore puts files and registry keys back together.
- Retention: batches can expire after N days (off by default), and a size cap enforces total
  quarantine size; locked files can be scheduled for deletion on reboot.

### 8.9 Duplicates

Three passes, each making the next affordable:

1. Walk and stat - sizes only, nothing opened.
2. Drop every size that nothing else shares - most files are unique by size alone and are never read.
3. Hash the first 64 KB of survivors, then fully hash only what still collides.

Bounded by a 200k-file ceiling and an abort signal checked between files (not only in I/O).
Grouping is pure and separate (`duplicateGroups.js`): what counts as a candidate, what a group
wastes (not what it occupies), and which copy survives (`KEEP` strategies, oldest by default).

### 8.10 Speed lessons to adopt, in priority order

1. ✅ **Allocated size from runlists** and the `$Bitmap` cross-check - both ship in `mft.rs`.
2. ✅ **Merge `$ATTRIBUTE_LIST` extension records** - ships in `mft.rs`; out-of-record `$DATA`
   no longer counts as zero.
3. **Persist measured sizes and decorations with SWR** instead of gating on a journal check -
   answer instantly from the last snapshot, refresh behind it.
4. **Atomic cache writes** (temp + rename) - still open; we write our scan index directly.
5. **Fold the tree to a byte budget** - still open; we cap at 128 children but have no
   serialized-size budget or per-extension fold breakdown.
6. **Live progress tree** for long HDD scans - the UI currently shows nothing until the end.
7. **Stream work to the UI** (per-rule/per-drive messages) instead of one final payload.
8. **Elevated work stays in a thin worker** that receives its inputs via files and writes its
   result to a file - never trust an elevated process's stderr.
9. **Cancel semantics by operation**: instant for read-only scans, finish-the-current-rule for
   destructive cleans, with a grace backstop.
10. **Honest stats everywhere**: excluded/withheld/folded/unknown counts are displayed, never
    dropped.

### 8.11 Mapping to our upgrade steps (section 6)

- Step 1 gets the module map from 8.3 (registry/accounts/store/chocolatey/extensions/unregistered).
- Step 2 gets the size store policy from 8.3 (`folder_sizes.rs`: 24 h fresh, 30 days usable).
- Step 5 gets the tiered review from 8.4 (possible tier unticked, no bulk select).
- Step 6 gets quarantine semantics from 8.8 (rename, export before delete, manifest, restore).
- Step 7 gets 8.1 and 8.10 items 1, 2, 5, 6.
- Step 8 gets 8.5 (rule schema, scan/execute split, worker, cancel semantics, guard handoff).
- Step 9 gets 8.6 (seven sources, StartupApproved bit, three keys, read-only notes).
- Step 10 gets 8.7 (two tiers, honest nulls, NVMe SMART).
- Step 11 gets 8.2 and 8.10 items 3, 4.
- Step 12 gets 8.9 (three-pass duplicates, keep strategy).

---

## 9. The file-manager reference: what it is and how it is built

The reference file manager (v1.3.0, MIT) is a Windows (plus macOS beta, Linux in progress) file manager written
from scratch in Rust with a GPUI fork (`gelenmedya/rf-gpui`, `gpui-component`). One person drives
the product; more than 4,000 automated tests run before every push, and the speed numbers come
from a built-in Settings > Speed test so anyone can re-measure them.

Workspace crates (`_ref/file-manager/crates/`):

| Crate | Role |
| --- | --- |
| `rf-app` | UI, main app and `directlook` binaries, workspace/tabs, previews, pages |
| `rf-win` | Windows and shell integration plus the file-operation engines |
| `rf-core` | Platform-neutral model: entries, sorting, rename planning, treemap, tags, shelf, preview math |
| `rf-archive` | Archive browse/extract/create/edit (wraps its own `rarchive` RAR engine) |
| `rf-convert`, `rf-player`, `rf-nearby`, `rf-elevate`, `rf-dialog`, `rf-glass`, `rf-shellguard`, `rf-launcher` | Converter, media player, nearby-device LAN transfer, elevation helper, Open/Save dialog, glass backdrop, Explorer guard, installer launcher |
| `rf-linux`, `rf-mac`, `macos/` | Other platforms |

Published numbers on one machine (Ryzen 7 9800X3D, 32 GB, NVMe SSD, Windows 11):

| Task | Reference | File Explorer |
| --- | --- | --- |
| Open a folder of 100,000 files | 101 ms (52 ms for small folders; 237 ms from a cold process) | 1,148 ms |
| Copy 10,000 small files (40 MB) C: to E: | 1.0 s | 17.0 s |
| Copy 150 photos and clips (3.3 GB) | 0.70 s | 1.32 s |
| Copy 10,000 small files to a DRAM-less exFAT SSD | 3.9 s | 44.9 s |
| 20,000 files to the Recycle Bin | 0.02 s | 2.3 s |
| Name search across 3.6M entries ("rapor") | 0.38 s | 1.8 s (11-32 s on slower runs) |
| Space preview content ready | 24-86 ms (JPEG), 23-44 ms (code) | - |

---

## 10. How the reference opens files and folders fast

The rule is the same everywhere: **the UI thread never touches the disk.** Listing, icons,
thumbnails, the context menu and every copy run on worker threads; the UI thread only merges
batches and paints.

### 10.1 Folder listing (`rf-win/src/listing.rs`, `rf-app/src/folder_view.rs`)

1. **Fastest Win32 enumeration**: `FindFirstFileExW` with `FindExInfoBasic` (no short 8.3 names
   generated) and `FIND_FIRST_EX_LARGE_FETCH` (the network stack fetches more than one entry
   per round trip). `FindNextFileW` fills one reusable `WIN32_FIND_DATAW` buffer. One call
   returns name, size, both timestamps, attributes and the reparse tag - no per-entry `stat`.
2. **Streaming batches, not one big result**: entries are pushed to `on_batch` every 512
   entries (`list_dir(dir, 512, cancelled, on_batch)`), so the first rows paint at once and the
   rest fill in while the user already scrolls. `cancelled` is polled between batches; navigating
   away stops the old listing immediately.
3. **One dedicated listing thread per view**: the view owns a channel; the worker sends batches;
   the UI thread merges and paints. Nothing in the list path blocks the frame.
4. **Read-ahead before the window exists** (`rf-app/src/launch_prefetch.rs`): when a second
   launch hands a folder to the running app (tray, `Win+E`, "show in folder"), the path line
   arrives about 22 ms after launch, the new window takes about 24 ms to make, and the listing
   starts on a thread named `rf-list-ahead` the moment the line arrives. The view takes over
   that reading (`take`/`relay`) if it shows the same folder within 3 s. Plain local drive-letter
   folders only.
5. **Lazy, deferred disk work on the click path** (`rf-app/src/nav_touch.rs`): path checks that
   would touch the disk (is this path inside an archive? is this a virtual folder?) are answered
   from the name alone when possible and verified off the UI thread.
6. **Resident background process** (Settings > Advanced, on by default): closing the last
   window leaves the app running, so opening a folder from Explorer or `Win+E` skips process
   start entirely (52 ms vs 180 ms on an empty folder).
7. **GPU fast start** (`rf-app/src/fast_start.rs`): the first window is drawn by the CPU
   rasterizer while the GPU device is created on another thread; it switches over about a
   tenth of a second later. The device creation time is remembered per machine, and the fast
   start is only used where that time was >= 60 ms. First window: 310 ms -> 199 ms.
8. **Name index for search** (`rf-win/src/nameindex.rs`, `indexer.rs`, `mft.rs`, `usn.rs`):
   struct-of-arrays index (parent id, name id, attributes; 9 bytes per entry; names stored once,
   UTF-8), built in parallel below-normal priority, or from a single sequential read of the
   NTFS MFT when elevated. Saved to disk; on start, the volume change journal (read without
   admin rights) lists only the folders that changed. A recursive watcher keeps it current while
   running. Searches run on background-priority threads and match each distinct name once.

### 10.2 Icons, thumbnails and previews

- `image_cache.rs`: in-memory LRU cache of decoded icons/thumbnails with a byte budget; misses
  go to a low-priority worker pool; rows draw an instant Lucide symbol fallback until the real
  image arrives (`icons.rs` categorizes by extension with zero I/O).
- `rf-win/src/thumb_disk.rs`: finished thumbnails are also stored as JPEG (q85) or QOI files
  under the app data folder, so a folder opens faster the second time. A 13 KB read costs
  0.18 ms against re-decoding a 4K photo. Plain file-type icons are not stored (too cheap).
- `thumbs.rs`: shell icons/thumbnails through `IShellItemImageFactory` on a worker pool, never
  the UI thread.
- `rf-core/src/previewpane.rs`: the layout rules (what fits at which pane width, splitter
  arithmetic) are pure functions with tests.
- DirectLook (`rf-app/src/look/`) is a separate process for Space preview, so a heavy video never
  weighs on the file manager; JPEG content ready in 24-86 ms, H.264 first frame in 146-185 ms.

### 10.3 Watching changes on a 100,000-file folder

`rf-win/src/watch.rs` wraps `ReadDirectoryChangesW` through `notify`, debounced. A re-listing
runs on a background thread (~70 ms for 100,000 files), merges in ~7-8 ms of UI work, and keeps
selection and cursor on the selected file. Measured with ~1,000 files renamed per second:
median UI frame 2.1 ms, p99 7.9 ms.

### 10.4 Why this feels fast compared with our app

Our `crates/vfs/src/local.rs` uses `std::fs::read_dir` + `symlink_metadata` + `metadata` per
entry, sorts the whole list, and returns one `DirListing`; `Tab::load()` does it synchronously.
The reference does one `FindFirstFileExW` walk per folder, streams batches into the view, and keeps
all disk work on a worker. Porting the listing path is the single highest-value change for
perceived speed.

---

## 11. How the reference copies fast, and how every listed feature works

### 11.1 The copy engine (`rf-win/src/fastcopy.rs`, 2,334 lines)

Own engine built on `CopyFile2`, not the shell's one-at-a-time pipeline:

1. **Parallel files, tuned per disk kind** (`threads_for_kind`): an NVMe SSD gets
   `cores.clamp(4, 16)` files at once, a SATA SSD `cores.clamp(4, 8)`, a network share or unknown
   disk 2, a spinning disk (`Hdd`) and a USB stick **exactly 1** (parallel writes on an HDD or a
   stick interleave clusters and slow it down). The thread count is the minimum allowed by any
   source or destination volume; each volume is queried once, not once per file. Users can
   override a drive's kind in Settings > Advanced.
2. **`CopyFile2` per file** keeps attributes, timestamps and alternate data streams, and gives a
   progress callback for byte-accurate progress, pause, speed limit and cancel. Files above 8 MB
   are copied unbuffered and started first (they set the pace; small files fill the gaps).
   Files above 2 GB use `COPY_FILE_RESTARTABLE` when a journal is present.
3. **Per-folder write locks**: threads may not write into the same folder at once, but different
   folders run in parallel. Measured 20,000 files: ~3,400 files/s in folder order vs ~6,500/s
   spread.
4. **Moves on one volume are renames** (instant, 64 KB progress weight); across volumes it is a
   copy, and each source file is deleted only after its copy checks out.
5. **Replace is safe**: copy to a temporary name, swap in at the end, so a failed or cancelled
   replace never destroys the existing file.
6. **Conflicts are ours**: folders merge; each clashing file is collected and shown once in one
   list (Replace, Skip, Keep Both, or "Copy as...").
7. **Crash-safe journal**: the planned job list is written and synced to disk before the first
   byte; finished files are recorded as they complete; on next start `interrupted()` finds the
   job and `resume()` continues with the same conflict decisions, re-checking any file the
   journal or destination claims is done before skipping it.
8. **Verification**: Quick (size + mtime) and Full (read back from disk, not cache).
9. **Shell fallback**: items with links/junctions, a folder copied into itself, non-file-system
   paths, and files that fail here (in use, access denied) are retried through the Windows shell
   engine at the end, which can ask for elevation.

Same idea for deletes:

- `fastrecycle.rs`: moving to the Recycle Bin on a fixed NTFS drive is **one rename per item**
  into `X:\$Recycle.Bin\<SID>` as `$R<6 chars><ext>` plus a small `$I<same>` metadata record
  (version 2 format), when the bin exists, is switched on and has room; Explorer lists, restores
  and empties those items normally. 20,000 files: 20 ms vs 2.3 s for the shell engine.
- `fastdelete.rs`: permanent delete walks the tree in parallel, removes files in parallel, then
  removes emptied folders deepest-first; links and junctions are removed as links; failures fall
  back to the shell engine.

Why ours is slower: `crates/vfs/src/transfer.rs` uses rayon + `std::fs::copy` (one
`CopyFileEx` per file), which already runs in parallel but has no disk-kind tuning (parallel on
HDDs/USB sticks hurts), no per-folder lock, no temp-and-swap replace, no conflict UI, no
journal/resume, no verify and no move-as-rename fast path per file (only a top-level `rename`).

### 11.2 Feature map (file paths relative to `_ref/file-manager`)

**Browsing**

| Feature | How the reference builds it |
| --- | --- |
| Tabs dragged out into a window | `rf-app/src/workspace.rs`: a tab holds `left: FolderView` plus optional `right` (split pane), `pinned`, `name`, `opener`. Dragging a tab opens a click-through popup that draws the pill above all windows, hit-tests every window's top tab-bar snap band (with hysteresis), reorders live inside a bar and calls `tab_released_outside` on mouse-up outside, which moves the tab to a new window through the app's own cross-window tab move |
| Saved sessions | `workspace.rs` + `rf-app/src/settings.rs` (`NamedSession`, `SessionPane`, `SessionTabMark`): `session_record` stores tabs as location texts plus split panes and pinned/name marks; `remember_named` replaces by name or appends; sessions live in `settings.toml` (`saved_sessions`); restore rebuilds tabs and panes; auto-session saves tabs on close (`save_all_sessions`) |
| Dual pane | A tab optionally owns a second `FolderView` (`right_active` picks the focused pane); `folder_view/compare.rs` marks differences between the two listings off the UI thread (`rf_core::panecompare`) and can deep-compare contents as a Status Center job; Shift+F5/F6 copy/move to the other pane |
| Views: Details, grid, list, column, Photos | `folder_view.rs`: `ViewMode { Details, Grid, Columns }` and `GridStyle { Tiles (grid), Cards, List, Photos }`. Columns is Finder-style Miller columns; List fills column-by-column; Photos (`folder_view/photos.rs`) lays pictures in justified rows at their own aspect ratio with month headers, measured in fixed-height "units" so a virtualized `uniform_list` can draw variable-height rows. Details supports multi-column sort (Shift+click) and automatic column widths (`auto_cols.rs`) measured from the widest visible text |
| Grouping | Details/Grid group by date, type, size, name, tags, or any Windows property column (`folder_view/prop_cols.rs`, `rf_core/src/propcols.rs` `group_keys`); grouping follows the same pure sort-key code as sorting (`rf_core/src/sort.rs`) |
| Layout memory | `rf-app/src/layouts.rs`: per-folder view/sort/grouping remembered in `%APPDATA%\<app>\layouts.json`, written in the background; `layout_panel.rs` is the five-tile layout flyout |
| Preview pane | `rf-app/src/preview.rs` (large thumbnail, text/code preview, properties; content read on background threads) and `preview_dock.rs` (bottom position, splitter, pure rules in `rf_core/src/previewpane.rs`); separate DirectLook process for Space (`rf-app/src/look/`) |
| Colour tags | `rf-app/src/tags.rs` + `rf-core/src/tags.rs`: colored labels per path in `%APPDATA%\<app>\tags.json`; `wintags.rs` reads Windows' own `desktop.ini` `Prop5` tags so Explorer-tagged folders group correctly; tags are a Details column and a sort/group key |
| Shelf | `rf-core/src/shelf.rs` (ordered, unique, case-insensitive on Windows) + `rf-app/src/shelf_view.rs`: staging list collected from different folders via context menu or `Ctrl+Shift+S`; the pane opens itself when an item lands, and the workspace copies/moves/deletes them into the active folder |
| Network shares | `rf-win/src/network.rs`: browsing `\\server` (not listable with `FindFirstFile`) through `WNet` APIs, plus the user's network shortcuts; `netprobe.rs` asks a share's server for a quick answer so a sleeping server reports in about 2 s instead of a 21 s SMB timeout; all off the UI thread |
| FTP and SFTP | `rf-win/src/ftp.rs` uses WinINet (`FtpFindFirstFileW`, `FtpGetFileW`, no extra dependency, system proxy); `sftp.rs` is a pure-Rust SFTP client using the OpenSSH agent, passphrase-free `~/.ssh` keys, then a per-connection password (never stored), with `known_hosts` verification and an unknown-key prompt; connections are kept open for the next listing; `remote.rs` unifies both behind one interface so remote paths behave like `PathBuf`s in tabs |

**Files**

| Feature | How the reference builds it |
| --- | --- |
| Undo and redo | `rf-app/src/undo.rs`: the shell undo stack is not scriptable, so each operation records what it did (renames, copies, moves, Recycle Bin deletes, folder flattening) and runs the inverse; Recycle Bin undo finds items by their `$R` path |
| Bulk rename | `rf-core/src/rename.rs`: pure name computation and validation (find/replace plain or regex, counter pattern, case change, prefix/suffix; reports duplicates, sibling collisions, invalid names, reserved device names); `plan()` turns it into a swap-safe two-phase rename sequence with rollback; `rf-app/src/bulk_rename.rs` dialog shows a live preview with conflict highlighting and disables Apply while conflicts exist; `multi_rename.rs` edits several names in place from one rename box with token insertion (number, today's date, file date) |
| Folder sizes on demand | `rf-win/src/foldersize.rs`: a few shared worker threads at below-normal CPU priority list directories with `FindFirstFileExW`, serving all requested folders round-robin one directory at a time so a small folder never queues behind a huge one; reparse points are skipped; results are cached in memory and persisted across runs, persisted values shown immediately as provisional and re-measured when asked; the details Size column, preview pane and Properties all share the cache |
| Disk usage with a treemap | `rf-win/src/diskusage.rs` builds a compact struct-of-arrays tree (about 60 bytes plus name per entry; parents always have smaller ids so totals are one backwards pass, no recursion), walked in parallel by 4-8 below-normal-priority rayon threads, or from the MFT table when elevated (`DiskTree::from_mft`); keeps logical and on-disk sizes; `rf-app/src/disk_usage.rs` draws the current folder's children as a list biggest-first plus a squarified treemap (`rf-core/src/treemap.rs`: Bruls/Huizing/van Wijk layout, recursively one level deep), and a duplicate tab finds equal-content files |
| Full Explorer context menu | `rf-win/src/ctxmenu.rs`: native `IContextMenu` from the shell STA thread; `rf-app/src/fluent_menu.rs` draws the app's own Fluent-style menu instantly (quick icon row, cascading submenus) and loads shell items lazily into a "Show more options" submenu so the menu appears at once; Send to runs on its own thread; `dnd.rs` supplies CF_HDROP data for shell verbs |
| Drag and drop with every other app | `rf-win/src/dnd.rs`: standard shell data object (`IDataObject`/`CF_HDROP`, preferred drop effect, drag image) via `IDropTarget`/`IDragSource`; supports dragging out to Explorer, desktop, browsers, Outlook and back in; drop targets exist on tabs, pinned folders, folder rows and program rows; `cut_marks.rs` shows cut items dimmed |

Other things the same code brings for free (useful later): archive VFS (`rf-archive`), convert menu, DirectLook/Space, name index + quick search, rules-based file organizer (`rf-core/src/organize/`), Git status column, libraries and devices, 49 locales.

### 11.3 Nearby Send: cross-platform nearby device transfer (`crates/nearby`) ✅ shipped

Nearby Send sends files and folders to the same app on other computers in the same local network, the way AirDrop does. It is off until the user turns it on (Settings > Nearby Send), listens on a network port while the app runs (window open or tray resident), and the OS firewall may ask once. The user's own protocol doc is `docs/nearby-protocol.md` (protocol version 1); the code is `crates/rf-nearby` (about 2,400 lines, platform-free Rust used by Windows and, through UniFFI, macOS; Linux target listed) and the app side is the app's nearby service module.

**Crate, by module** (`rf-nearby/src/`):

| Module | Role |
| --- | --- |
| `discovery.rs` | mDNS / DNS-SD: advertises as `<device id>._<app>._udp.local.` and browses for others; shares port 5353 with the OS responder (address reuse); no server, no account. TXT records: `id`, `name`, `os`, `proto`, `vis` (`trusted` / `everyone`), optional `link` hint (`wifi:866`, `ethernet:1000`) |
| `identity.rs` | One key pair + self-signed X.509 cert made on first start and kept in the state folder (`cert.der`, `key.der`); fingerprint = SHA-256 of cert DER; device id = first 20 hex chars. An id is always recomputed from the cert shown in the TLS handshake, never trusted as text |
| `tls.rs` | TLS 1.3 over QUIC, ALPN `<app>-nearby/1`; mutual TLS where both sides show their self-signed cert and prove key possession. Trust is decided above TLS by cert fingerprint. `pairing_code()` derives the six-digit code from the TLS session (RFC 5705 exporter, label `<app> nearby pairing`, big-endian u64 mod 1,000,000) |
| `proto.rs` | Wire types and framing: 4-byte big-endian length + JSON UTF-8 (max 64 MiB) on the control stream; `Hello` (`proto`, `id`, `name`, `os`, `purpose: send { items } | pair | speed`), `Answer` (`accept`, `reason`, `resume` offsets), `FileHeader` (`index`, `offset`), `Done` (BLAKE3 hex per item), `Outcome`, `SpeedReport`, `PairConfirm`. Items list every file, empty folder and symlink (path NFC, `/`-separated, `size`, `dir`, optional `mode`, `mtime`, `link`) |
| `transfer.rs` | One QUIC connection per transfer or pairing. Sender opens a unidirectional stream per file (4 files at once, 1 MiB chunks, 4 MiB blocks), receiver writes to a staging path with a temporary suffix, checks BLAKE3 of every file, then renames top-level items into place. Resume offsets let a broken transfer continue and resend only damaged files. Final name clashes get ` (2)`, ` (3)` case-insensitively; unsafe paths (`..`, absolute, control chars) are refused; Windows-illegal names are sanitized; symlinks are sent as links only when the target stays inside the transferred item. Speed test: up stream 750 ms warm-up + 2 s count, then down, nothing touches disk; result kept per device |
| `trust.rs` | `trusted.json` in the state folder: paired devices by fingerprint, plus the last measured speed per trusted device |
| `lib.rs` | Public API is plain data (strings, numbers, simple enums/records) so a UniFFI wrapper is thin: `Nearby::start(Config, Arc<dyn NearbyListener>)` owns its own tokio runtime; listener gets peer found/lost/updated, offers, transfer progress and results on crate threads (UI hops to its main thread). Visibility: off / trusted devices only (default) / everyone for 10 minutes; max 4 waiting offers; max 16 connections before hello |

**Who is asked what (security model):**

| Receiver visibility | Sender trusted | Result |
| --- | --- | --- |
| off | either | connection refused |
| trusted only | yes | accepted into inbox without asking (if the app allows) or asked |
| trusted only | no | refused with reason |
| everyone | yes | as trusted-only yes |
| everyone | no | asked; no answer in 3 minutes = no |

Pairing: both users see the same six-digit code computed from the TLS session and confirm; only then is each added to the other's trusted list. Refusal reasons are fixed English strings (clients match on them): "only takes files from its trusted devices", "declined", "busy with other offers", "busy with another speed test", "arrived damaged".

**UI side** (about 1,200 lines in the app crate): service started from the main process only when the setting is on; settings page with nearby devices (paired + speed, unpaired), pairing code dialog, offer notification/question, Status Center cards for each transfer with progress, "Send to device" context menu item, and visibility switch (no one / paired devices / everyone for ten minutes; while the settings page is open everyone can see the device). Received files marked as downloaded so SmartScreen asks before running a program.

**Cross-platform dependencies:** `quinn` 0.11 (QUIC), `rustls` 0.23 with `ring`, `rcgen` 0.14 (self-signed cert), `mdns-sd` 0.13, `blake3`, `tokio` (multi-thread, net, fs, sync, time), `unicode-normalization`, `ring`. No platform code in `rf-nearby`; file I/O is plain `std`/`tokio`; ALPN and protocol version separate different app generations.

**How to reach it from our app (Windows, macOS, Linux):**

1. New workspace crate `crates/nearby` (platform-free) with the same module split: `proto`, `identity`, `trust`, `tls`, `discovery`, `transfer`, `lib` API over plain data. Keep the public API free of platform types so mobile/desktop wrappers can use it later.
2. Settings + lifecycle in `crates/vfs` or an app service module: off by default, one `Nearby` instance started with the main window (or background), listener events forwarded to the UI through a channel; transfers shown in the existing dock progress pill (or a transfers panel) and the context menu gets "Send to device...".
3. Firewall-safe UX: explain the one-time prompt, default visibility `trusted`, never auto-accept from unknown devices.
4. Tests: loopback transfer test (`rf-nearby/tests/loopback.rs` is the model - two peers on localhost, send a file and a folder, verify bytes and BLAKE3, resume after cancel, pairing code match/mismatch, refusal reasons, sanitized names, symlink containment), plus pure proto/serialize and name-sanitizing tests in `crates/core`.
5. Interop: if we want our app to talk to its devices, implement its protocol 1 exactly (service type, ALPN, frames, refusal strings). Otherwise keep our own service type and version.

---

## 13. Rust upgrade plan: Nearby Send slice (Step 22)

### Step 22 - Nearby Send (`crates/nearby` + settings page + Send menu) ✅ shipped
- New platform-free crate `crates/nearby`: `proto` (frames + types), `identity` (cert/key files, fingerprint, id, pairing code), `trust` (`trusted.json`), `tls` (rustls mutual TLS 1.3 with ALPN), `discovery` (mDNS advertise/browse via `mdns-sd`), `transfer` (send/receive/pair/speed over `quinn`, 4 parallel files, staging with a temporary suffix, BLAKE3 verify, resume offsets, safe-name mapping, symlink containment, final rename), `lib` (`Nearby::start(Config, listener)` owning a tokio runtime, visibility, max offers/connections).
- App side: `Settings > Nearby Send` (on/off, visibility, paired devices with measured/estimated speed, Test speed, pair code dialog), "Send to device" context menu, accept/decline offer prompt (3-minute timeout, 4-offer cap), transfer progress in the dock pill, received files marked as downloaded on Windows, firewall note.
- Tests: two-peer loopback suite modeled on `rf-nearby/tests/loopback.rs`; pure tests for item name sanitizing, frame limits, refusal reasons, target numbering, link containment.
- Gate: two instances on one machine (or two machines on a LAN) pair with the same code, send a folder with an empty dir and a large file, cancel mid-transfer and resume, and see the verified file at the destination with its mtime and mode.

---

## 12. Rust upgrade plan for Disk File Explorer: file-manager reference slices

These extend section 6. Apply the same rules: one feature per module in `crates/vfs` or
`apps/desktop/src/app/components`, pure logic in `crates/core` with tests, no blocking disk work
on the UI thread.

Status at a glance:

| Step | Area | Status |
| --- | --- | --- |
| 13 | Fast listing pipeline | ⏳ planned |
| 14 | Copy engine v2 | ⏳ planned |
| 15 | Undo/redo history | ⏳ planned |
| 16 | Bulk rename | ⏳ planned |
| 17 | More views, grouping and preview pane | ✅ shipped (polish open) |
| 18 | Tabs and panes | ✅ shipped (polish open) |
| 19 | Tags, Shelf, remote locations | ✅ shipped (polish open) |
| 20 | Folder sizes on demand, disk usage treemap refresh | ⏳ planned |
| 21 | Shell integration | ⏳ planned |
| 22 | Nearby Send | ✅ shipped |

Shipped in this pass: responsive shell for narrow windows (compact toolbars, dense rows,
clamped modals, fitting Miller columns and preview pane, compact dock/tab strip) and hover
tooltips on icon controls.

### Step 13 - Fast listing pipeline (highest impact) ⏳
- `crates/vfs/src/local.rs`: replace `read_dir` + per-entry metadata with a Win32 `FindFirstFileExW`
  walk (`FindExInfoBasic`, `FIND_FIRST_EX_LARGE_FETCH`) returning name, kind, size, mtime,
  ctime, attributes and reparse tag in one call; keep a `std` fallback for non-Windows.
- Stream entries in batches (about 512) from a dedicated thread to the view; cancel on navigate.
- Keep sorting and natural order in `crates/core` (pure, tested), not in the listing call.
- Add a read-ahead slot for a folder handed to the running app (tray/picker/second launch)
  and a resident-background option later.
- Gate: opening a 100k-file folder feels instant; UI thread does no disk calls while navigating.

### Step 14 - Copy engine v2 (`crates/vfs/src/transfer.rs` + new `fastcopy.rs`) ⏳
- Disk-kind detection (NVMe/SATA SSD, HDD, USB stick, network) and `threads_for_kind` exactly as
  above; minimum across source and destination volumes; query each volume once.
- `CopyFile2` per file (through the `windows` crate) with progress callback for byte progress,
  pause, speed cap and cancel; largest files first; per-folder write locks.
- Move = rename on the same volume, per file; copy-then-delete across volumes.
- Replace via temp name + swap; conflict list UI (Replace / Skip / Keep Both / Copy as).
- Job journal synced before the first byte, resume on next start, Quick/Full verify.
- Shell fallback for links, self-copy and failed files.
- Fast Recycle Bin (one rename + `$R`/`$I` pair on NTFS) and parallel permanent delete.

### Step 15 - Undo/redo history ⏳
- Record inverse operations for rename, copy, move, Recycle Bin delete and bulk rename in a new
  `undo` module; `Ctrl+Z` / `Ctrl+Y`; restore from the `$R` path after our own recycle.

### Step 16 - Bulk rename ⏳
- Pure computation and validation in `crates/core/src/rename.rs` (find/replace plain and regex,
  counter pattern, case, prefix/suffix, per-item errors), swap-safe two-phase plan with rollback.
- `components/bulk_rename.rs` dialog with live preview and conflict highlighting; F2 on a
  multi-selection opens it.

### Step 17 - More views, grouping and preview pane ✅ shipped (polish open)
- Done: `ViewMode` {Details, List, Grid, Columns (Miller), Photos} in `state.rs` and
  `components/file_list.rs`; narrower panes get dense rows (Name + Size only) and Miller
  columns sized to show about two columns; grouping by name/type/modified/size with group
  rows; per-folder layout memory in `settings.json` (`FolderLayout`, `layout_key`).
- Done: right-side preview pane (`components/side_preview.rs`) sharing
  `quick_look.rs::preview_body_for`; width shrinks on narrow panes.
- Done: responsive details/grid/photos/cards layout (cards reflow, filter chips wrap).
- Open: details multi-sort with Shift+click and auto column widths; justified photo rows
  with month headers; grouping by tag or property column; full off-UI-thread preview reads.

### Step 18 - Tabs and panes ✅ shipped (polish open)
- Done: drag a tab out into its own window (`components/tab_strip.rs` drag ghost +
  `ExplorerApp::new_window`), pinned and named tabs with re-sorting, tab close-others/
  duplicate menu.
- Done: saved sessions (`settings.rs` `SavedSession`, `components/sessions.rs`), automatic
  last-session save and restore on launch, named sessions.
- Done: dual pane per window (`components/panes.rs`, `Pane` state in `state.rs`) with
  pane compare (`compare_listings`, `components/panes.rs::compare_modal`) and reveal row in
  pane; responsive dual pane down to ~900 px windows.
- Done: compact tab strip (icon-only Sessions/Command, smaller tab titles, hidden brand) and
  clamped modal sizes.
- Open: drag-to-reorder / cross-window snap bands (drag-out is per tab, not docking);
  copy/move to the other pane shortcut; split per tab (today panes are window-wide);
  deep folder compare as a background job.

### Step 19 - Tags, Shelf, remote locations ✅ shipped (polish open)
- Done: colour tags stored in `settings.json` (`tags`), context-menu swatches
  (`components/tags.rs`), dots in every view and the Details row.
- Done: Shelf staging list (`settings.rs` `shelf`, `components/shelf.rs`) with context-menu
  add, `Ctrl Shift A`, reveal/remove/clear, kept across restarts.
- Done: network shares via `NetServerEnum`/`NetShareEnum` (`crates/vfs/src/network.rs`) and
  UNC browsing; FTP via own RFC 959 passive client (`crates/vfs/src/ftp.rs`); SFTP via
  russh + russh-sftp with password and key auth, `known_hosts` check and unknown-key prompt
  (`crates/vfs/src/sftp.rs`); unified remote layer (`crates/vfs/src/remote.rs`) and connect/
  question modals (`components/remote.rs`).
- Done: hover tooltips for icon-only remote/shell controls.
- Open: sorting/grouping by tag and reading Windows `desktop.ini` tags; OpenSSH agent keys for
  SFTP; WinINet/system proxy FTP; live validation against real FTP/SFTP/SMB hosts.

### Step 20 - Folder sizes on demand, disk usage treemap refresh ⏳
- Port the round-robin below-normal-priority folder-size workers and persisted provisional cache.
- Disk usage: struct-of-arrays tree, backwards-pass totals, logical + on-disk sizes, squarified
  recursive treemap, MFT path when elevated, duplicate tab.

### Step 21 - Shell integration ⏳
- Native `IContextMenu` on an STA thread, shown through a lazy "Show more options" submenu so the
  app's own menu opens instantly; Send to on its own thread.
- Drag out with `CF_HDROP`/`IDataObject` and drag image; drop targets on tabs, sidebar pins and
  folder rows; `IDropTarget` for files coming in from Explorer and other apps.

### Porting rules for the file-manager reference
- Pure logic goes in `crates/core` with unit tests (rename plan, treemap, sort keys, preview
  layout, shelf list). Win32 work stays in `crates/vfs` behind small traits, so non-Windows
delegates compile.
- Worker threads at below-normal priority for background scans and folder sizes; the UI thread
  only receives batches.
- Honest numbers and states: provisional sizes are labelled, skipped folders counted, conflicts
  and errors named per item.
- Keep `_ref/file-manager` only for reading; do not copy code verbatim - MIT permits it, but port
  the idea to our types and tests.
