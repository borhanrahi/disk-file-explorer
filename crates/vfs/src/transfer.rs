//! Fast, cancellable file transfers with byte progress.
//!
//! Files are copied in parallel with rayon while the kernel does the actual
//! copy (`CopyFile2` on Windows, restartable so an interrupted file resumes
//! on the next attempt). Every finished file is verified by size before it
//! counts as copied. Progress lives in atomics so a UI thread can poll it
//! without locking.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rayon::prelude::*;

/// The plan and progress of a copy in flight, on disk.
///
/// The plan (source -> target pairs) is written once before the first byte,
/// and every finished target is appended to a sidecar log. Both files are
/// removed when the transfer ends, so a leftover pair means a crash happened
/// and the copy can be resumed.
pub struct CopyJournal {
    plan: PathBuf,
    done: PathBuf,
    append: Mutex<()>,
}

impl CopyJournal {
    fn paths() -> Option<(PathBuf, PathBuf)> {
        let dir = crate::data_dir()?;
        Some((dir.join("copy-journal.json"), dir.join("copy-journal.done")))
    }

    fn from_paths(plan: PathBuf, done: PathBuf) -> Self {
        CopyJournal {
            plan,
            done,
            append: Mutex::new(()),
        }
    }

    fn start_at(
        plan: PathBuf,
        done: PathBuf,
        entries: &[(PathBuf, PathBuf)],
    ) -> Option<CopyJournal> {
        if let Some(parent) = plan.parent() {
            std::fs::create_dir_all(parent).ok()?;
        }
        let rows: Vec<(&str, &str)> = entries
            .iter()
            .map(|(source, target)| {
                (
                    source.to_str().unwrap_or_default(),
                    target.to_str().unwrap_or_default(),
                )
            })
            .collect();
        let text = serde_json::to_string(&rows).ok()?;
        std::fs::write(&plan, text).ok()?;
        std::fs::write(&done, "").ok()?;
        Some(CopyJournal::from_paths(plan, done))
    }

    /// Write the plan for a new transfer.
    pub fn start(entries: &[(PathBuf, PathBuf)]) -> Option<CopyJournal> {
        let (plan, done) = Self::paths()?;
        Self::start_at(plan, done, entries)
    }

    fn mark_done(&self, target: &Path) {
        use std::io::Write;

        let _guard = self.append.lock().ok();
        if let Ok(mut file) = std::fs::OpenOptions::new().append(true).open(&self.done) {
            let _ = writeln!(file, "{}", target.to_string_lossy());
        }
    }

    /// Remove both files: the transfer finished or was discarded.
    pub fn finish(&self) {
        let _ = std::fs::remove_file(&self.plan);
        let _ = std::fs::remove_file(&self.done);
    }

    fn pending_at(plan: &Path, done: &Path) -> Option<Vec<(PathBuf, PathBuf)>> {
        let text = std::fs::read_to_string(plan).ok()?;
        let rows: Vec<(String, String)> = serde_json::from_str(&text).ok()?;
        let done_text = std::fs::read_to_string(done).unwrap_or_default();
        let finished: std::collections::HashSet<&str> = done_text.lines().map(str::trim).collect();
        let pending: Vec<(PathBuf, PathBuf)> = rows
            .into_iter()
            .map(|(source, target)| (PathBuf::from(source), PathBuf::from(target)))
            .filter(|(_, target)| {
                let text = target.to_string_lossy();
                !finished.contains(text.as_ref())
            })
            .collect();
        (!pending.is_empty()).then_some(pending)
    }

    /// Source -> target pairs still missing from a crashed transfer.
    pub fn pending() -> Option<Vec<(PathBuf, PathBuf)>> {
        let (plan, done) = Self::paths()?;
        Self::pending_at(&plan, &done)
    }

    /// Open the journal left on disk, for resuming.
    pub fn open() -> Option<CopyJournal> {
        let (plan, done) = Self::paths()?;
        plan.is_file().then(|| CopyJournal::from_paths(plan, done))
    }

    /// Throw the leftover journal away.
    pub fn discard() {
        if let Some((plan, done)) = Self::paths() {
            let _ = std::fs::remove_file(plan);
            let _ = std::fs::remove_file(done);
        }
    }

    /// Copy the entries again, resuming each partial file through the
    /// kernel's restartable copy, and mark them done as they finish.
    fn resume(
        &self,
        entries: &[(PathBuf, PathBuf)],
        progress: &TransferProgress,
    ) -> TransferOutcome {
        let mut outcome = TransferOutcome::default();
        for (source, target) in entries {
            if progress.cancelled.load(Ordering::Relaxed) {
                outcome.cancelled = true;
                break;
            }
            if let Some(parent) = target.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            match copy_file(source, target, progress) {
                Ok(bytes) => {
                    outcome.files += 1;
                    outcome.bytes += bytes;
                    self.mark_done(target);
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {
                    outcome.cancelled = true;
                    break;
                }
                Err(_) => outcome.skipped += 1,
            }
        }
        if !outcome.cancelled {
            self.finish();
        }
        outcome
    }
}

/// Resume the journal a crash left behind, if any.
pub fn resume_pending(progress: &TransferProgress) -> Option<TransferOutcome> {
    let entries = CopyJournal::pending()?;
    let journal = CopyJournal::open()?;
    Some(journal.resume(&entries, progress))
}

/// Shared progress for one paste operation (which may cover several sources).
#[derive(Clone, Default)]
pub struct TransferProgress {
    pub total: Arc<AtomicU64>,
    pub done: Arc<AtomicU64>,
    pub cancelled: Arc<AtomicBool>,
    pub finished: Arc<AtomicBool>,
}

impl TransferProgress {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn ratio(&self) -> f32 {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 {
            return 0.;
        }
        (self.done.load(Ordering::Relaxed) as f32 / total as f32).clamp(0., 1.)
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct TransferOutcome {
    pub files: u64,
    pub bytes: u64,
    pub skipped: u64,
    pub cancelled: bool,
}

#[derive(Default)]
struct Plan {
    dirs: Vec<PathBuf>,
    files: Vec<(PathBuf, PathBuf, u64)>,
    skipped: u64,
}

impl Plan {
    fn bytes(&self) -> u64 {
        self.files.iter().map(|(_, _, size)| *size).sum()
    }
}

/// Copy `from` into `to` (which must not exist yet).
pub fn copy_tree(
    from: &Path,
    to: &Path,
    progress: &TransferProgress,
) -> std::io::Result<TransferOutcome> {
    copy_tree_planned(from, to, progress, false)
}

/// Like [`copy_tree`], but records the plan and every finished file on disk,
/// so a crash in the middle can be resumed later with [`resume_pending`].
pub fn copy_tree_journaled(
    from: &Path,
    to: &Path,
    progress: &TransferProgress,
) -> std::io::Result<TransferOutcome> {
    copy_tree_planned(from, to, progress, true)
}

fn copy_tree_planned(
    from: &Path,
    to: &Path,
    progress: &TransferProgress,
    journaled: bool,
) -> std::io::Result<TransferOutcome> {
    let mut plan = Plan::default();
    walk(from, to, &mut plan)?;
    progress.total.fetch_add(plan.bytes(), Ordering::Relaxed);

    let journal = if journaled {
        let entries: Vec<(PathBuf, PathBuf)> = plan
            .files
            .iter()
            .map(|(source, target, _)| (source.clone(), target.clone()))
            .collect();
        CopyJournal::start(&entries)
    } else {
        None
    };

    for dir in &plan.dirs {
        std::fs::create_dir_all(dir)?;
    }

    let copied = AtomicU64::new(0);
    let files = AtomicU64::new(0);
    let result = plan
        .files
        .par_iter()
        .try_for_each(|(source, target, size)| {
            if progress.cancelled.load(Ordering::Relaxed) {
                return Err(std::io::Error::new(ErrorKind::Interrupted, "cancelled"));
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            copy_file(source, target, progress)?;
            if let Some(journal) = &journal {
                journal.mark_done(target);
            }
            copied.fetch_add(*size, Ordering::Relaxed);
            files.fetch_add(1, Ordering::Relaxed);
            Ok(())
        });

    let outcome = match result {
        Ok(()) => Ok(TransferOutcome {
            files: files.load(Ordering::Relaxed),
            bytes: copied.load(Ordering::Relaxed),
            skipped: plan.skipped,
            cancelled: false,
        }),
        Err(error) if error.kind() == ErrorKind::Interrupted => Ok(TransferOutcome {
            files: files.load(Ordering::Relaxed),
            bytes: copied.load(Ordering::Relaxed),
            skipped: plan.skipped,
            cancelled: true,
        }),
        Err(error) => Err(error),
    };
    if let (Some(journal), Ok(_)) = (&journal, &outcome) {
        // A finished or deliberately cancelled copy needs no resume; only a
        // crash (which never returns here) leaves the journal behind.
        journal.finish();
    }
    outcome
}

/// Move `from` to `to`, falling back to copy + delete across volumes.
pub fn move_tree(
    from: &Path,
    to: &Path,
    progress: &TransferProgress,
) -> std::io::Result<TransferOutcome> {
    if std::fs::rename(from, to).is_ok() {
        progress.total.fetch_add(1, Ordering::Relaxed);
        progress.done.fetch_add(1, Ordering::Relaxed);
        return Ok(TransferOutcome {
            files: 1,
            bytes: 0,
            skipped: 0,
            cancelled: false,
        });
    }
    let outcome = copy_tree(from, to, progress)?;
    if !outcome.cancelled {
        remove_path(from)?;
    }
    Ok(outcome)
}

#[cfg(windows)]
fn copy_file(source: &Path, target: &Path, progress: &TransferProgress) -> std::io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{
        COPY_FILE_RESTARTABLE, COPYFILE2_CALLBACK_CHUNK_FINISHED, COPYFILE2_EXTENDED_PARAMETERS,
        COPYFILE2_MESSAGE, COPYFILE2_MESSAGE_ACTION, COPYFILE2_PROGRESS_CANCEL,
        COPYFILE2_PROGRESS_CONTINUE, CopyFile2,
    };
    use windows::core::PCWSTR;

    struct Callback {
        last: AtomicU64,
        done: Arc<AtomicU64>,
        cancelled: Arc<AtomicBool>,
    }

    unsafe extern "system" fn callback(
        message: *const COPYFILE2_MESSAGE,
        data: *const std::ffi::c_void,
    ) -> COPYFILE2_MESSAGE_ACTION {
        if data.is_null() || message.is_null() {
            return COPYFILE2_PROGRESS_CONTINUE;
        }
        let data = unsafe { &*(data as *const Callback) };
        if data.cancelled.load(Ordering::Relaxed) {
            return COPYFILE2_PROGRESS_CANCEL;
        }
        let message = unsafe { &*message };
        if message.Type == COPYFILE2_CALLBACK_CHUNK_FINISHED {
            let transferred = unsafe { message.Info.ChunkFinished.uliTotalBytesTransferred };
            let last = data.last.swap(transferred, Ordering::Relaxed);
            data.done
                .fetch_add(transferred.saturating_sub(last), Ordering::Relaxed);
        }
        COPYFILE2_PROGRESS_CONTINUE
    }

    let source_wide: Vec<u16> = source
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let target_wide: Vec<u16> = target
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let data = Callback {
        last: AtomicU64::new(0),
        done: progress.done.clone(),
        cancelled: progress.cancelled.clone(),
    };
    // RESTARTABLE keeps a partial target on failure, so calling again with
    // the same names resumes the copy where it stopped.
    let parameters = COPYFILE2_EXTENDED_PARAMETERS {
        dwSize: std::mem::size_of::<COPYFILE2_EXTENDED_PARAMETERS>() as u32,
        dwCopyFlags: COPY_FILE_RESTARTABLE,
        pfCancel: std::ptr::null_mut(),
        pProgressRoutine: Some(callback),
        pvCallbackContext: &data as *const Callback as *mut std::ffi::c_void,
    };
    let result = unsafe {
        CopyFile2(
            PCWSTR(source_wide.as_ptr()),
            PCWSTR(target_wide.as_ptr()),
            Some(&parameters),
        )
    };
    if let Err(error) = result {
        if progress.cancelled.load(Ordering::Relaxed) {
            return Err(std::io::Error::new(ErrorKind::Interrupted, "cancelled"));
        }
        return Err(std::io::Error::other(error.message().to_string()));
    }
    // Verify what landed: the kernel copied the bytes, but a short or stale
    // target must never pass as success.
    let source_size = std::fs::metadata(source).map(|md| md.len()).unwrap_or(0);
    let target_size = std::fs::metadata(target).map(|md| md.len()).unwrap_or(0);
    if source_size != target_size {
        let _ = std::fs::remove_file(target);
        return Err(std::io::Error::other(format!(
            "copy verification failed: {target_size} of {source_size} bytes"
        )));
    }
    let last = data.last.load(Ordering::Relaxed);
    progress
        .done
        .fetch_add(source_size.saturating_sub(last), Ordering::Relaxed);
    Ok(source_size)
}

#[cfg(not(windows))]
fn copy_file(source: &Path, target: &Path, progress: &TransferProgress) -> std::io::Result<u64> {
    let size = std::fs::copy(source, target)?;
    progress.done.fetch_add(size, Ordering::Relaxed);
    Ok(size)
}

/// Delete a file or a whole directory tree.
///
/// A big folder of small files is the slow case for the kernel, so the tree
/// is walked and removed in parallel, and read-only flags are cleared first
/// (Windows refuses to delete read-only entries).
pub fn remove_path(path: &Path) -> std::io::Result<()> {
    let metadata = std::fs::symlink_metadata(path)?;
    remove_entry(path, &metadata)
}

fn remove_entry(path: &Path, metadata: &std::fs::Metadata) -> std::io::Result<()> {
    clear_read_only(path, metadata);
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            // Never follow a link or junction into the tree: remove the link
            // itself, a directory link as a directory.
            return match std::fs::remove_dir(path) {
                Ok(()) => Ok(()),
                Err(_) => std::fs::remove_file(path),
            };
        }
    }
    let file_type = metadata.file_type();
    if file_type.is_dir() {
        return remove_tree(path);
    }
    if file_type.is_symlink() {
        // A link to a directory is removed as a directory, not a file.
        return match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(_) => std::fs::remove_dir(path),
        };
    }
    std::fs::remove_file(path)
}

fn remove_tree(dir: &Path) -> std::io::Result<()> {
    let entries: Vec<(PathBuf, std::fs::Metadata)> = std::fs::read_dir(dir)?
        .map(|entry| {
            let entry = entry?;
            let metadata = entry.metadata()?;
            Ok((entry.path(), metadata))
        })
        .collect::<std::io::Result<_>>()?;
    entries
        .par_iter()
        .try_for_each(|(path, metadata)| remove_entry(path, metadata))?;
    std::fs::remove_dir(dir)
}

/// Windows refuses to delete read-only entries; clear the flag first.
fn clear_read_only(path: &Path, metadata: &std::fs::Metadata) {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
        if metadata.file_attributes() & FILE_ATTRIBUTE_READONLY != 0 {
            let mut permissions = metadata.permissions();
            permissions.set_readonly(false);
            let _ = std::fs::set_permissions(path, permissions);
        }
    }
    #[cfg(not(windows))]
    let _ = (path, metadata);
}

fn walk(from: &Path, to: &Path, plan: &mut Plan) -> std::io::Result<()> {
    let metadata = std::fs::symlink_metadata(from)?;
    if is_link(&metadata) {
        plan.skipped += 1;
        return Ok(());
    }
    if metadata.is_dir() {
        plan.dirs.push(to.to_path_buf());
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            walk(&entry.path(), &to.join(entry.file_name()), plan)?;
        }
    } else {
        plan.files
            .push((from.to_path_buf(), to.to_path_buf(), metadata.len()));
    }
    Ok(())
}

fn is_link(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("dfe-transfer-{name}-{nanos}"))
    }

    #[test]
    fn copies_a_tree_and_reports_bytes() {
        let root = scratch("copy");
        let source = root.join("source");
        let target = root.join("target");
        std::fs::create_dir_all(source.join("nested")).unwrap();
        std::fs::write(source.join("a.txt"), b"12345").unwrap();
        std::fs::write(source.join("nested").join("b.txt"), b"123").unwrap();

        let progress = TransferProgress::default();
        let outcome = copy_tree(&source, &target, &progress).unwrap();

        assert_eq!(outcome.bytes, 8);
        assert_eq!(outcome.files, 2);
        assert!(!outcome.cancelled);
        assert_eq!(progress.total.load(Ordering::Relaxed), 8);
        assert_eq!(progress.done.load(Ordering::Relaxed), 8);
        assert_eq!(
            std::fs::read(target.join("nested").join("b.txt")).unwrap(),
            b"123"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_cancelled_copy_stops_before_writing() {
        let root = scratch("cancel");
        let source = root.join("source");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("a.bin"), vec![7u8; 4096]).unwrap();

        let progress = TransferProgress::default();
        progress.cancel();
        let outcome = copy_tree(&source, &root.join("target"), &progress).unwrap();

        assert!(outcome.cancelled);
        assert_eq!(outcome.files, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_move_within_one_volume_renames() {
        let root = scratch("move");
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("a.txt");
        let target = root.join("b.txt");
        std::fs::write(&source, b"hello").unwrap();

        let progress = TransferProgress::default();
        let outcome = move_tree(&source, &target, &progress).unwrap();

        assert_eq!(outcome.files, 1);
        assert!(!source.exists());
        assert_eq!(std::fs::read(&target).unwrap(), b"hello");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_journal_keeps_only_unfinished_files() {
        let root = scratch("journal");
        std::fs::create_dir_all(&root).unwrap();
        let plan = root.join("plan.json");
        let done = root.join("done.log");
        let first = (root.join("src-a"), root.join("dst-a"));
        let second = (root.join("src-b"), root.join("dst-b"));
        let journal =
            CopyJournal::start_at(plan.clone(), done.clone(), &[first.clone(), second.clone()])
                .unwrap();
        journal.mark_done(&first.1);
        assert_eq!(CopyJournal::pending_at(&plan, &done), Some(vec![second]));
        journal.finish();
        assert!(CopyJournal::pending_at(&plan, &done).is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn resuming_a_journal_copies_the_rest() {
        let root = scratch("resume");
        let source = root.join("source");
        let target = root.join("target");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("a.txt"), b"one").unwrap();
        std::fs::write(source.join("b.txt"), b"two").unwrap();
        let plan = root.join("plan.json");
        let done = root.join("done.log");
        let entries = vec![
            (source.join("a.txt"), target.join("a.txt")),
            (source.join("b.txt"), target.join("b.txt")),
        ];
        let journal = CopyJournal::start_at(plan.clone(), done.clone(), &entries).unwrap();
        // Pretend the first file already made it before the crash.
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("a.txt"), b"one").unwrap();
        journal.mark_done(&target.join("a.txt"));
        let pending = CopyJournal::pending_at(&plan, &done).unwrap();
        assert_eq!(pending.len(), 1);
        let progress = TransferProgress::default();
        let outcome = journal.resume(&pending, &progress);
        assert_eq!(outcome.files, 1);
        assert_eq!(std::fs::read(target.join("b.txt")).unwrap(), b"two");
        assert!(CopyJournal::pending_at(&plan, &done).is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn removes_a_read_only_tree() {
        let root = scratch("remove");
        let nested = root.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        for index in 0..64 {
            let file = nested.join(format!("file-{index}.txt"));
            std::fs::write(&file, b"data").unwrap();
            let mut permissions = std::fs::metadata(&file).unwrap().permissions();
            permissions.set_readonly(true);
            std::fs::set_permissions(&file, permissions).unwrap();
        }
        remove_path(&root).unwrap();
        assert!(!root.exists());
    }
}
