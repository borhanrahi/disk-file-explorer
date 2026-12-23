//! Quarantine: removed files and registry keys kept together so one Undo
//! restores the whole batch.
//!
//! Files are moved (renamed) into a batch folder - never copied and deleted -
//! and registry keys are exported with `reg export` *before* they are removed.
//! A manifest records exactly what was taken and where it came from.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// One thing to take away.
#[derive(Clone, Debug)]
pub struct QuarantineItem {
    pub path: String,
    pub kind: QuarantineKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuarantineKind {
    File,
    Registry,
}

/// A stored batch, as the UI lists it.
#[derive(Clone, Debug)]
pub struct QuarantineBatch {
    pub id: String,
    /// Unix seconds.
    pub created: u64,
    pub items: usize,
    pub size: u64,
}

/// One item that could not be taken, and why.
#[derive(Clone, Debug)]
pub struct QuarantineFailure {
    pub path: String,
    pub error: String,
}

/// What a quarantine run did: the batch that can undo it (when anything
/// moved), the items that stayed behind, and the ones that were already gone.
#[derive(Clone, Debug, Default)]
pub struct QuarantineOutcome {
    pub batch: Option<QuarantineBatch>,
    pub failures: Vec<QuarantineFailure>,
    pub skipped: usize,
}

impl QuarantineOutcome {
    /// The paths that stayed behind - what the uninstaller retries.
    pub fn failed_paths(&self) -> Vec<String> {
        self.failures
            .iter()
            .map(|failure| failure.path.clone())
            .filter(|path| !path.is_empty())
            .collect()
    }
}

struct ManifestRow {
    kind: QuarantineKind,
    size: u64,
    stored: String,
    original: String,
}

/// Take the items away. Returns the batch that can undo them.
pub fn quarantine(items: &[QuarantineItem]) -> Result<QuarantineBatch, String> {
    let root = quarantine_root().ok_or("No local data directory")?;
    quarantine_at(&root, items)
}

/// Take the items away and keep every item that could not be moved, so the UI
/// can name the process holding it instead of showing one joined error string.
pub fn quarantine_report(items: &[QuarantineItem]) -> QuarantineOutcome {
    match quarantine_root() {
        Some(root) => quarantine_report_at(&root, items),
        None => QuarantineOutcome {
            failures: vec![QuarantineFailure {
                path: String::new(),
                error: "No local data directory".to_string(),
            }],
            ..QuarantineOutcome::default()
        },
    }
}

/// Same, into an explicit root (tests, and callers that choose their own).
pub fn quarantine_report_at(root: &Path, items: &[QuarantineItem]) -> QuarantineOutcome {
    match take(root, items) {
        Ok(outcome) => outcome,
        Err(error) => QuarantineOutcome {
            failures: vec![QuarantineFailure {
                path: String::new(),
                error,
            }],
            ..QuarantineOutcome::default()
        },
    }
}

/// The batch-or-error view, kept for callers that only need the end result.
pub fn quarantine_at(root: &Path, items: &[QuarantineItem]) -> Result<QuarantineBatch, String> {
    let outcome = quarantine_report_at(root, items);
    match outcome.batch {
        Some(batch) => Ok(batch),
        None => Err(outcome
            .failures
            .iter()
            .map(|failure| format!("{}: {}", failure.path, failure.error))
            .collect::<Vec<_>>()
            .join("; ")),
    }
}

fn take(root: &Path, items: &[QuarantineItem]) -> Result<QuarantineOutcome, String> {
    if items.is_empty() {
        return Ok(QuarantineOutcome::default());
    }
    let created = now_seconds();
    let batch_dir = create_batch_dir(root, created)?;
    let files_dir = batch_dir.join("files");
    #[cfg(windows)]
    let registry_dir = batch_dir.join("registry");
    std::fs::create_dir_all(&files_dir).map_err(|error| error.to_string())?;

    let mut rows = Vec::new();
    let mut total = 0u64;
    let mut failures: Vec<QuarantineFailure> = Vec::new();
    let mut skipped = 0usize;
    for (index, item) in items.iter().enumerate() {
        match item.kind {
            QuarantineKind::File => {
                let source = Path::new(&item.path);
                if !source.exists() {
                    skipped += 1; // already gone
                    continue;
                }
                let size = if source.is_dir() {
                    crate::cleanup::dir_size(source)
                } else {
                    std::fs::metadata(source)
                        .map(|metadata| metadata.len())
                        .unwrap_or(0)
                };
                let name = source
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| "item".to_string());
                let stored = format!("{index}-{}", sanitize(&name));
                let target = files_dir.join(&stored);
                match std::fs::rename(source, &target) {
                    Ok(()) => {
                        total = total.saturating_add(size);
                        rows.push(ManifestRow {
                            kind: item.kind,
                            size,
                            stored,
                            original: item.path.clone(),
                        });
                    }
                    Err(error) => failures.push(QuarantineFailure {
                        path: item.path.clone(),
                        error: error.to_string(),
                    }),
                }
            }
            QuarantineKind::Registry => {
                #[cfg(windows)]
                {
                    std::fs::create_dir_all(&registry_dir).map_err(|error| error.to_string())?;
                    let stored = format!("{index}.reg");
                    let export = registry_dir.join(&stored);
                    let exported = crate::hidden_command("reg")
                        .args(["export", &item.path, &export.to_string_lossy(), "/y"])
                        .output()
                        .map(|output| output.status.success())
                        .unwrap_or(false);
                    if !exported {
                        failures.push(QuarantineFailure {
                            path: item.path.clone(),
                            error: "could not export".to_string(),
                        });
                        continue;
                    }
                    match crate::leftovers::delete_registry_key(&item.path) {
                        Ok(()) => rows.push(ManifestRow {
                            kind: item.kind,
                            size: 0,
                            stored,
                            original: item.path.clone(),
                        }),
                        Err(error) => failures.push(QuarantineFailure {
                            path: item.path.clone(),
                            error,
                        }),
                    }
                }
                #[cfg(not(windows))]
                failures.push(QuarantineFailure {
                    path: item.path.clone(),
                    error: "registry is Windows-only".to_string(),
                });
            }
        }
    }

    let manifest = rows
        .iter()
        .map(|row| {
            format!(
                "{}\t{}\t{}\t{}\n",
                match row.kind {
                    QuarantineKind::File => "F",
                    QuarantineKind::Registry => "R",
                },
                row.size,
                row.stored,
                row.original
            )
        })
        .collect::<String>();
    std::fs::write(batch_dir.join("manifest.tsv"), manifest).map_err(|error| error.to_string())?;

    if rows.is_empty() {
        let _ = std::fs::remove_dir_all(&batch_dir);
        return Ok(QuarantineOutcome {
            batch: None,
            failures,
            skipped,
        });
    }
    Ok(QuarantineOutcome {
        batch: Some(QuarantineBatch {
            id: batch_dir
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default(),
            created,
            items: rows.len(),
            size: total,
        }),
        failures,
        skipped,
    })
}

/// Every stored batch, newest first.
pub fn list_batches() -> Vec<QuarantineBatch> {
    match quarantine_root() {
        Some(root) => list_batches_at(&root),
        None => Vec::new(),
    }
}

fn list_batches_at(root: &Path) -> Vec<QuarantineBatch> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut batches: Vec<QuarantineBatch> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| {
            let id = entry.file_name().to_string_lossy().to_string();
            let created = id
                .split('-')
                .next()
                .and_then(|value| value.parse().ok())
                .unwrap_or(0);
            let rows = read_manifest(&entry.path().join("manifest.tsv"));
            let size = rows.iter().map(|row| row.size).sum();
            Some(QuarantineBatch {
                id,
                created,
                items: rows.len(),
                size,
            })
        })
        .collect();
    batches.sort_by(|a, b| b.created.cmp(&a.created));
    batches
}

/// Put a batch back where it came from. Returns how many items were restored.
pub fn restore_batch(id: &str) -> Result<usize, String> {
    let root = quarantine_root().ok_or("No local data directory")?;
    restore_batch_at(&root, id)
}

fn restore_batch_at(root: &Path, id: &str) -> Result<usize, String> {
    let batch_dir = root.join(id);
    let rows = read_manifest(&batch_dir.join("manifest.tsv"));
    if rows.is_empty() {
        return Err("That batch has nothing recorded".to_string());
    }
    let mut restored = 0;
    let mut failures = Vec::new();
    for row in rows {
        match row.kind {
            QuarantineKind::File => {
                let stored = batch_dir.join("files").join(&row.stored);
                if !stored.exists() {
                    continue;
                }
                let target = Path::new(&row.original);
                if let Some(parent) = target.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                match std::fs::rename(&stored, target) {
                    Ok(()) => restored += 1,
                    Err(error) => failures.push(format!("{}: {error}", row.original)),
                }
            }
            QuarantineKind::Registry => {
                #[cfg(windows)]
                {
                    let stored = batch_dir.join("registry").join(&row.stored);
                    let output = crate::hidden_command("reg")
                        .args(["import", &stored.to_string_lossy()])
                        .output();
                    if output
                        .map(|output| output.status.success())
                        .unwrap_or(false)
                    {
                        restored += 1;
                    } else {
                        failures.push(format!("{}: could not import", row.original));
                    }
                }
                #[cfg(not(windows))]
                failures.push(format!("{}: registry is Windows-only", row.original));
            }
        }
    }
    if restored > 0 || failures.is_empty() {
        let _ = std::fs::remove_dir_all(&batch_dir);
    }
    if failures.is_empty() {
        Ok(restored)
    } else {
        Err(failures.join("; "))
    }
}

/// Throw a batch away for good.
pub fn delete_batch(id: &str) -> Result<(), String> {
    let root = quarantine_root().ok_or("No local data directory")?;
    delete_batch_at(&root, id)
}

fn delete_batch_at(root: &Path, id: &str) -> Result<(), String> {
    std::fs::remove_dir_all(root.join(id)).map_err(|error| error.to_string())
}

/// Drop batches older than `days`. Returns how many went.
pub fn purge_expired(days: u64) -> usize {
    match quarantine_root() {
        Some(root) => purge_expired_at(&root, days),
        None => 0,
    }
}

fn purge_expired_at(root: &Path, days: u64) -> usize {
    if days == 0 {
        return 0;
    }
    let cutoff = now_seconds().saturating_sub(days.saturating_mul(86_400));
    list_batches_at(root)
        .into_iter()
        .filter(|batch| batch.created < cutoff)
        .filter(|batch| delete_batch_at(root, &batch.id).is_ok())
        .count()
}

/// Keep the quarantine under `max_bytes`, oldest batches first.
pub fn enforce_size_cap(max_bytes: u64) -> usize {
    match quarantine_root() {
        Some(root) => enforce_size_cap_at(&root, max_bytes),
        None => 0,
    }
}

fn enforce_size_cap_at(root: &Path, max_bytes: u64) -> usize {
    let mut batches = list_batches_at(root);
    let mut total: u64 = batches.iter().map(|batch| batch.size).sum();
    let mut removed = 0;
    while total > max_bytes {
        let Some(batch) = batches.pop() else {
            break;
        };
        if delete_batch_at(root, &batch.id).is_ok() {
            total = total.saturating_sub(batch.size);
            removed += 1;
        } else {
            break;
        }
    }
    removed
}

pub fn quarantine_root() -> Option<PathBuf> {
    Some(dirs::data_local_dir()?.join("rustex").join("quarantine"))
}

fn create_batch_dir(root: &Path, created: u64) -> Result<PathBuf, String> {
    std::fs::create_dir_all(root).map_err(|error| error.to_string())?;
    for attempt in 0.. {
        let candidate = root.join(format!("{created}-{attempt}"));
        if !candidate.exists() {
            std::fs::create_dir_all(&candidate).map_err(|error| error.to_string())?;
            return Ok(candidate);
        }
    }
    unreachable!()
}

fn read_manifest(path: &Path) -> Vec<ManifestRow> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(4, '\t');
            let kind = match parts.next()? {
                "R" => QuarantineKind::Registry,
                _ => QuarantineKind::File,
            };
            Some(ManifestRow {
                kind,
                size: parts.next()?.parse().ok()?,
                stored: parts.next()?.to_string(),
                original: parts.next()?.to_string(),
            })
        })
        .collect()
}

fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_' | ' ') {
                character
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    if cleaned.is_empty() {
        "item".to_string()
    } else {
        cleaned
    }
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("dfe-quarantine-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn files_are_taken_and_restored_together() {
        let root = scratch("roundtrip");
        let store = root.join("quarantine");
        let first = root.join("a.txt");
        let second = root.join("nested").join("b.bin");
        std::fs::create_dir_all(second.parent().unwrap()).unwrap();
        std::fs::write(&first, b"hello").unwrap();
        std::fs::write(&second, b"12345").unwrap();

        let batch = quarantine_at(
            &store,
            &[
                QuarantineItem {
                    path: first.to_string_lossy().to_string(),
                    kind: QuarantineKind::File,
                },
                QuarantineItem {
                    path: second.to_string_lossy().to_string(),
                    kind: QuarantineKind::File,
                },
            ],
        )
        .unwrap();

        assert_eq!(batch.items, 2);
        assert_eq!(batch.size, 10);
        assert!(!first.exists());
        assert!(!second.exists());
        assert_eq!(list_batches_at(&store).len(), 1);

        let restored = restore_batch_at(&store, &batch.id).unwrap();
        assert_eq!(restored, 2);
        assert_eq!(std::fs::read(&first).unwrap(), b"hello");
        assert_eq!(std::fs::read(&second).unwrap(), b"12345");
        assert!(list_batches_at(&store).is_empty());

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn deleting_a_batch_is_permanent() {
        let root = scratch("delete");
        let store = root.join("quarantine");
        let file = root.join("gone.txt");
        std::fs::write(&file, b"x").unwrap();
        let batch = quarantine_at(
            &store,
            &[QuarantineItem {
                path: file.to_string_lossy().to_string(),
                kind: QuarantineKind::File,
            }],
        )
        .unwrap();
        delete_batch_at(&store, &batch.id).unwrap();
        assert!(list_batches_at(&store).is_empty());
        assert!(!file.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_missing_item_is_skipped_and_the_rest_still_move() {
        let root = scratch("partial");
        let store = root.join("quarantine");
        let file = root.join("kept.txt");
        std::fs::write(&file, b"x").unwrap();
        let outcome = quarantine_report_at(
            &store,
            &[
                QuarantineItem {
                    path: file.to_string_lossy().to_string(),
                    kind: QuarantineKind::File,
                },
                QuarantineItem {
                    path: root.join("never-there.txt").to_string_lossy().to_string(),
                    kind: QuarantineKind::File,
                },
            ],
        );
        assert_eq!(outcome.skipped, 1);
        assert!(outcome.failures.is_empty());
        assert!(outcome.failed_paths().is_empty());
        assert_eq!(outcome.batch.map(|batch| batch.items), Some(1));
        assert!(!file.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_failed_item_keeps_its_own_path() {
        let root = scratch("failure");
        let store = root.join("quarantine");
        // A registry key that does not exist cannot be exported.
        let outcome = quarantine_report_at(
            &store,
            &[QuarantineItem {
                path: r"HKCU\Software\dfe-does-not-exist".to_string(),
                kind: QuarantineKind::Registry,
            }],
        );
        assert!(outcome.batch.is_none());
        assert_eq!(
            outcome.failed_paths(),
            vec![r"HKCU\Software\dfe-does-not-exist"]
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
