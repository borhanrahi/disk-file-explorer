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
| Inventory from registry | Both Uninstall keys (HKLM/HKCU, 32/64-bit views), plus per-user from every account (`programs/registry.rs`, `accounts.rs`) | ✅ both views, current user only |
| Microsoft Store / AppX apps | PowerShell package inventory, package folders measured (`programs/store.rs`, `package_icons.rs`) | ✗ |
| Chocolatey packages | `choco list` style inventory merged into the same model (`programs/chocolatey.rs`) | ✗ |
| Browser extensions | Chrome/Edge/Firefox extension manifests as removable entries (`programs/extensions.rs`) | ✗ |
| Unregistered folders | "Program Files" folders nothing registered claims, offered as removable (`programs/unregistered.rs`) | ✗ |
| Dedupe & merge | Same app from several sources merged into one row (`programs/collate.rs`) | ◐ registry duplicates |
| Measured sizes | Install folder walked and summed, cached on disk (`programs/sizes.rs`, `folder_sizes.rs`, `walk.rs`) | ◐ registry EstimatedSize only |
| Versions / install dates | Normalized and displayed (`programs/versions.rs`, `dates.rs`) | ◐ version only |
| Real icons | Extracted from exe/lnk/package (`programs/icons.rs`) | ✗ (letter badges) |
| Running detection | Locks or processes show "running, close it first" (`programs/running.rs`) | ◐ uninstall command execution only |
| Protection rules | Windows components and other programs' folders are never offered (`programs/protection.rs`) | ✗ |
| Broken entries | Flagged, force-removable (`Broken` badge) | ✅ |
| Uninstall execution | Vendor command, silent flags, answer the wizard, elevate when asked (740), **wait for it to finish** | ✅ runs command, waits, elevates |
| Install monitoring | Record what an installer changed so a later uninstall removes exactly that (`InstallMonitorDialog`) | ✗ |
| Leftover scan | Files, registry keys and scheduled tasks after uninstall, graded certain/likely/possible (`scan_leftovers`) | ◐ files + registry, confidence score |
| Leftover review modal | Unticked by default for "possible", delete selected, quarantine | ◐ checked by default, delete via Recycle Bin |
| Quarantine + undo | Batch folder with manifest; restore files and exported registry keys together (`quarantine.js`) | ✗ |
| Batch uninstall | Queue several, one review at the end (`BatchUninstallModal`) | ✅

### Disk Map / Disk Analyzer

| Feature | How the reference does it | Ours |
| --- | --- | --- |
| NTFS `$MFT` scan | Raw volume read, runlist, records, fixups (`ntfs/scanVolume.js`) | ✅ Rust `crates/vfs/src/mft.rs` |
| Parallel / chunked IO | 4 MB sequential chunks; parsing in worker threads | ✅ 32 MB chunks, rayon parse, reader thread |
| Logical **and** allocated size | `$DATA` real size and runlist allocation per file | ◐ real size only (from `$DATA`) |
| Alternate data streams / index allocation | Summed separately for honest totals | ✗ |
| `$Bitmap` ground truth | Record 6 read to compare used space against the volume | ✗ |
| Extension records | `$ATTRIBUTE_LIST` split `$DATA` merged by base record | ✗ |
| Hard links | Counted once per record, extra names reported | ◐ counted once (tree by record) |
| Sparse/compressed | Flagged and reported | ✗ |
| Exclusions | User's folders/extensions honored, omissions reported (`diskExclusions.js`) | ✗ |
| Tree folding | Per-folder file cap + byte budget + size floor so a huge drive fits memory (`foldFiles.js`) | ◐ child cap 128 per folder |
| Live progress tree | Depth-limited partial tree while the walk runs (`liveTree.js`) | ✗ |
| Saved scans / compare | Snapshot of a scan, later diffed (`HistoryView`, `compareScans.js`) | ✅ snapshot save + diff (folder sizes)
| Search / export / largest files | In-tree search, CSV/JSON export, largest-files view | ◐ largest files; no search/export
| Elevated worker | Scan in an elevated worker process, results via NDJSON file (string limit!) | ◐ same process, relaunch elevated
| Treemap + sunburst | Frontend rendering | ✅ both

### Deep Clean (Junk Cleaner)

| Feature | Reference | Ours |
| --- | --- | --- |
| Data-driven rules | `cleaners.json`: 129 rules / 44 categories, each normalized to an `actions` array | ◐ ~7 fixed junk locations
| Action types | delete, shell, sqlite.vacuum, winreg, json, cookie, chrome.*, mozilla.*, deepscan, wipe-free-space | ◐ delete only
| Preview sizes | Per-rule measured size, locked/held counts, accessibility | ◐ folder sizes
| Per-software presence | Rules for software you don't have are hidden | ✗ |
| User rules / imports | Custom locations + BleachBit import | ✗ |
| Safety guards | ~30 default protected paths, 24 h age guard, user exclusions added not replacing | ◐ junk list is fixed
| Elevation | Elevated clean worker, per-job | ◐ entire app restart
| Progress | Job runner with per-rule progress and cancel | ◐ progress field exists
| Recycle bin / free-space wipe | Separate actions | ◐ recycle bin size shown

### Startup

| Feature | Reference | Ours |
| --- | --- | --- |
| Run/RunOnce keys (HKLM/HKCU, 32/64) | ✅ | ✅
| Policy Run key | ✅ | ✗
| Startup folders | ✅ | ✅
| Scheduled tasks | ✅ (filtered to non-Microsoft) | ✗
| Automatic services | ✅ (filtered) | ✗
| Store startup tasks | ✅ | ✗
| Enable/disable | `StartupApproved` registry writes, Task Manager compatible | ◐ delete only
| Read-only entries | Note where to switch them instead | ✗

### Drive health

| Feature | Reference | Ours |
| --- | --- | --- |
| Disk identity/health | `Get-PhysicalDisk` unelevated | ✗ |
| Wear, temperature, power-on hours | `Get-StorageReliabilityCounter` elevated | ✗ |
| NVMe SMART log | Direct log page read unelevated | ✗ |

### Cross-cutting

| Feature | Reference | Ours |
| --- | --- | --- |
| Snapshot cache (stale-while-revalidate) | Yes, atomic JSON snapshots | ◐ scan index with journal + TTL
| Live tree during scan | Yes | ✗ |
| Quarantine (undo removals) | Yes | ✗
| Duplicates | Yes | ✅ find + delete
| i18n (40 languages) | Yes | ✗ English only
| Dashboard | Yes | ✗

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

What is left from the reference: allocated sizes and streams, `$Bitmap` cross-check, extension
records, exclusions, byte-budget folding, live progress, search/export, and saved-scan compare.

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

### Step 1 - Uninstaller inventory completeness
- `crates/vfs/src/apps.rs` split into `apps/{registry,store,chocolatey,collate,model}.rs`.
- Store apps: PowerShell package inventory + measured package folder sizes.
- Chocolatey: parse `choco list` output.
- Merge duplicates across sources; keep `InstalledApp` the value type.
- Tests: registry fixture parsing, merge of the same app from two sources.

### Step 2 - Measured sizes, running detection, protection
- Folder-size cache module (`folder_cache.rs` pattern from reference).
- `running.rs`: detect locked exe via `CreateFile` share check.
- Protection rules: never offer Windows/system paths for removal.
- Show real sizes in rows instead of `EstimatedSize`.

### Step 3 - Icons and metadata
- Extract real icons from exe/lnk (already have icon rendering for files); versions and dates.

### Step 4 - Install monitoring
- Start a monitor before launching an installer: record file/registry changes to a journal file;
  a later uninstall removes exactly that.

### Step 5 - Leftover scan hardening
- Scheduled tasks (`schtasks` or Task Scheduler COM), per-value registry leftovers,
  confidence grading, unticked-by-default for "possible".

### Step 6 - Quarantine and undo
- `crates/vfs/src/quarantine.rs`: batch dir + manifest (JSON lines), atomic rename of files,
  `reg export` for keys before delete, restore all, retention and size caps.
- Leftover delete and junk clean both route through it; one Undo restores a batch.

### Step 7 - Disk Map completion
- Allocated sizes from runlists; alternate streams and index allocation split.
- `$Bitmap` used-space cross-check.
- Extension records (`$ATTRIBUTE_LIST`).
- Exclusions honored and reported.
- Byte-budget folding (`fold.rs`) with exact totals.
- Live progress tree while scanning.
- Search + CSV/JSON export.
- Saved scans compared in the analyzer (extend snapshot format).

### Step 8 - Deep Clean rule engine
- `crates/vfs/src/clean/` with a serde-free rule model (or add serde - already in workspace),
  action enum `Delete/Shell/SqliteVacuum/Registry/Json/Cookie/...`, `scan(rule)` and
  `execute(rule)` split.
- Rule data file; guards module (protected paths, age guard, user exclusions).
- Elevated worker process for the clean job, NDJSON results.
- Junk Cleaner page reads rules, scans, shows sizes, cleans selected.

### Step 9 - Startup completion
- Add policy Run key, scheduled tasks, automatic services, Store startup tasks.
- Toggle through `StartupApproved` instead of delete; read-only entries get a note.

### Step 10 - Drive health
- `Get-PhysicalDisk` identity + Windows health verdict (no elevation).
- Optional elevated reliability counters (wear, temperature, hours) with honest nulls.
- NVMe SMART log read later if wanted.

### Step 11 - Snapshot/SWR caching
- Generalize `snapshotStore` in Rust: versioned file, atomic temp+rename.
- `stale_while_revalidate` helper for icons/app lists/junk sizes.
- Keep the USN journal check for MFT scans.

### Step 12 - Duplicates and dashboard
- Duplicates already exist; add a quarantine-backed delete and grouping UI.
- Dashboard: drive bars, biggest programs, junk total, drive health - the reference's landing page.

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
