//! Fast, cancellable file transfers with byte progress.
//!
//! Files are copied in parallel with rayon while the kernel does the actual
//! copy. Progress lives in atomics so a UI thread can poll it without locking.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rayon::prelude::*;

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
    let mut plan = Plan::default();
    walk(from, to, &mut plan)?;
    progress
        .total
        .fetch_add(plan.bytes(), Ordering::Relaxed);

    for dir in &plan.dirs {
        std::fs::create_dir_all(dir)?;
    }

    let copied = AtomicU64::new(0);
    let files = AtomicU64::new(0);
    let result = plan.files.par_iter().try_for_each(|(source, target, size)| {
        if progress.cancelled.load(Ordering::Relaxed) {
            return Err(std::io::Error::new(ErrorKind::Interrupted, "cancelled"));
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(source, target)?;
        copied.fetch_add(*size, Ordering::Relaxed);
        files.fetch_add(1, Ordering::Relaxed);
        progress.done.fetch_add(*size, Ordering::Relaxed);
        Ok(())
    });

    match result {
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
    }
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

/// Delete a file or a whole directory tree.
pub fn remove_path(path: &Path) -> std::io::Result<()> {
    if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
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
        plan.files.push((from.to_path_buf(), to.to_path_buf(), metadata.len()));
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
        assert_eq!(std::fs::read(target.join("nested").join("b.txt")).unwrap(), b"123");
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
}
