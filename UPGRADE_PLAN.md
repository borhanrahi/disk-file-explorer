# UPGRADE PLAN

Research notes on the MIT-licensed reference app **Prune** (clone kept in `_ref/prune`, ignored by git),
plus an ordered, Rust-first plan for growing Disk File Explorer. Every item below can be picked up
alone; the `_ref` clone is only needed while verifying a detail and can be deleted once this
document is trusted.

Rule from the owner: **implement everything in Rust**, guided by `rust-best-practices`
(small cohesive modules, borrow before cloning, explicit errors, tests as documentation).

---

## 1. What the reference app is

Prune is a Windows 10/11 disk-space toolkit:

- **3.x (shipped):** Electron shell + Express backend (Node) + React frontend, with the NTFS
  reader and cleaner engine written in JavaScript.
- **4.0 (in progress):** a native rewrite in `native/` - Rust, GPUI-style UI
  (`prune-app`), engine (`prune-core`), CLI (`prune-cli`). So far `prune-core` contains the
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
| Uninstaller engine (Rust) | `native/crates/prune-core/src/programs/` |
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
- Keep comparing against `_ref/prune` while porting; delete the clone when a feature is done.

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
document is trusted. File paths are relative to `_ref/prune`.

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

### 8.3 The Rust Applications engine (`native/crates/prune-core/src/programs`)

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
