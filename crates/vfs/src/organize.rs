//! Apply an organizer plan and keep one undo journal.
//!
//! Only the plan's ready steps run. Moves and renames are recorded in reverse
//! so Undo can put every file back; Recycle Bin steps are listed but restored
//! from the bin itself, because the organizer never deletes permanently.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use dfe_core::organize::{OrganizeInput, OrganizePlan, PlanAction};
use serde::{Deserialize, Serialize};

/// One move that Undo reverses: `to` goes back to `from`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalEntry {
    pub from: String,
    pub to: String,
}

/// The last applied batch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OrganizeJournal {
    pub id: u64,
    pub at: u64,
    pub root: String,
    pub entries: Vec<JournalEntry>,
    /// Files sent to the Recycle Bin (undoable from there, not from here).
    pub recycled: Vec<String>,
}

impl OrganizeJournal {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.recycled.is_empty()
    }
}

/// What one Apply did.
#[derive(Debug, Clone, Default)]
pub struct OrganizeOutcome {
    pub moved: usize,
    pub renamed: usize,
    pub recycled: usize,
    /// (path, reason) per item that stayed put.
    pub failed: Vec<(String, String)>,
    pub journal: Option<OrganizeJournal>,
}

impl OrganizeOutcome {
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if self.moved > 0 {
            parts.push(format!("moved {}", self.moved));
        }
        if self.renamed > 0 {
            parts.push(format!("renamed {}", self.renamed));
        }
        if self.recycled > 0 {
            parts.push(format!("{} to the Recycle Bin", self.recycled));
        }
        if !self.failed.is_empty() {
            parts.push(format!("{} failed", self.failed.len()));
        }
        if parts.is_empty() {
            "Nothing was organized".to_string()
        } else {
            parts.join(", ")
        }
    }
}

/// What one Undo did.
#[derive(Debug, Clone, Default)]
pub struct UndoOutcome {
    pub restored: usize,
    /// (path, reason) per item that could not go back.
    pub failed: Vec<(String, String)>,
    /// Items that are in the Recycle Bin and must be restored from there.
    pub recycled: usize,
}

impl UndoOutcome {
    pub fn summary(&self) -> String {
        let mut text = format!("Restored {} item(s)", self.restored);
        if !self.failed.is_empty() {
            text.push_str(&format!(", {} failed", self.failed.len()));
        }
        if self.recycled > 0 {
            text.push_str(&format!(
                "; {} item(s) are in the Recycle Bin - restore them from there",
                self.recycled
            ));
        }
        text
    }
}

/// The files directly inside a folder, sorted by name.
pub fn collect_inputs(root: &str) -> Result<Vec<OrganizeInput>, String> {
    let mut inputs = Vec::new();
    let entries = fs::read_dir(root).map_err(|error| format!("Could not read {root}: {error}"))?;
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if !file_type.is_file() {
            continue;
        }
        let metadata = entry.metadata().ok();
        let size = metadata
            .as_ref()
            .map(|metadata| metadata.len())
            .unwrap_or(0);
        let modified_ms = metadata
            .and_then(|metadata| metadata.modified().ok())
            .and_then(system_ms);
        inputs.push(OrganizeInput::new(
            entry.path().to_string_lossy().to_string(),
            size,
            modified_ms,
        ));
    }
    inputs.sort_by(|a, b| a.path.to_lowercase().cmp(&b.path.to_lowercase()));
    Ok(inputs)
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn system_ms(time: SystemTime) -> Option<u64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_millis() as u64)
}

/// Run the ready steps of a plan and save the undo journal.
pub fn apply_plan(plan: &OrganizePlan) -> OrganizeOutcome {
    let path = journal_path();
    apply_plan_to(plan, path.as_deref())
}

fn apply_plan_to(plan: &OrganizePlan, journal_path: Option<&Path>) -> OrganizeOutcome {
    let mut outcome = OrganizeOutcome::default();
    let mut journal = OrganizeJournal {
        id: now_ms(),
        at: now_ms(),
        root: plan.root.clone(),
        ..Default::default()
    };
    for step in plan.steps.iter().filter(|step| step.ready()) {
        match step.action {
            PlanAction::Recycle => match trash::delete(&step.source) {
                Ok(()) => {
                    outcome.recycled += 1;
                    journal.recycled.push(step.source.clone());
                }
                Err(error) => outcome
                    .failed
                    .push((step.source.clone(), error.to_string())),
            },
            PlanAction::Move | PlanAction::Rename => {
                let Some(target) = step.target.as_deref() else {
                    continue;
                };
                match move_file(Path::new(&step.source), Path::new(target)) {
                    Ok(()) => {
                        if step.action == PlanAction::Move {
                            outcome.moved += 1;
                        } else {
                            outcome.renamed += 1;
                        }
                        journal.entries.push(JournalEntry {
                            from: step.source.clone(),
                            to: target.to_string(),
                        });
                    }
                    Err(error) => outcome.failed.push((step.source.clone(), error)),
                }
            }
        }
    }
    if !journal.is_empty() {
        // A new batch replaces the old journal: only the latest can be undone.
        if let Some(path) = journal_path {
            let _ = save_journal(path, &journal);
        }
        outcome.journal = Some(journal);
    }
    outcome
}

/// Run `from -> to` moves in a swap-safe order and journal what moved, so
/// [`undo_last`] puts every file back.
pub fn apply_moves(pairs: &[(String, String)]) -> OrganizeOutcome {
    apply_moves_to(pairs, journal_path().as_deref())
}

fn apply_moves_to(pairs: &[(String, String)], journal_path: Option<&Path>) -> OrganizeOutcome {
    let mut outcome = OrganizeOutcome::default();
    let mut journal = OrganizeJournal {
        id: now_ms(),
        at: now_ms(),
        ..Default::default()
    };
    for (from, to, temporary) in dfe_core::rename::order_moves(pairs) {
        match move_file(Path::new(&from), Path::new(&to)) {
            Ok(()) => {
                journal.entries.push(JournalEntry { from, to });
                if !temporary {
                    outcome.moved += 1;
                }
            }
            Err(error) => outcome.failed.push((from, error)),
        }
    }
    if !journal.is_empty() {
        if let Some(path) = journal_path {
            let _ = save_journal(path, &journal);
        }
        outcome.journal = Some(journal);
    }
    outcome
}

/// Undo the last applied batch, when there is one.
pub fn undo_last() -> Option<UndoOutcome> {
    let path = journal_path()?;
    undo_from(&path)
}

/// The batch Undo would reverse.
pub fn last_journal() -> Option<OrganizeJournal> {
    let path = journal_path()?;
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// The net `original -> final` pairs of a journal, following its hops. A swap
/// records three hops (a->temp, b->a, temp->b); the net pairs are a->b, b->a.
pub fn net_pairs(journal: &OrganizeJournal) -> Vec<(String, String)> {
    let mut map: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for entry in &journal.entries {
        let origin = map
            .remove(&entry.from)
            .unwrap_or_else(|| entry.from.clone());
        map.insert(entry.to.clone(), origin);
    }
    map.into_iter()
        .map(|(current, origin)| (origin, current))
        .collect()
}

fn undo_from(path: &Path) -> Option<UndoOutcome> {
    let text = fs::read_to_string(path).ok()?;
    let journal: OrganizeJournal = serde_json::from_str(&text).ok()?;
    let mut outcome = UndoOutcome {
        recycled: journal.recycled.len(),
        ..Default::default()
    };
    // Put every file back where it came from, in a swap-safe order: the
    // forward batch may have swapped names.
    let inverse: Vec<(String, String)> = net_pairs(&journal)
        .into_iter()
        .map(|(origin, current)| (current, origin))
        .collect();
    for (from, to, temporary) in dfe_core::rename::order_moves(&inverse) {
        if !Path::new(&from).exists() {
            outcome
                .failed
                .push((to.clone(), "the moved file is no longer there".to_string()));
            continue;
        }
        if Path::new(&to).exists() {
            outcome
                .failed
                .push((to.clone(), "something already has that name".to_string()));
            continue;
        }
        match move_file(Path::new(&from), Path::new(&to)) {
            Ok(()) => {
                if !temporary {
                    outcome.restored += 1;
                }
            }
            Err(error) => outcome.failed.push((to, error)),
        }
    }
    if outcome.failed.is_empty() {
        let _ = fs::remove_file(path);
    }
    Some(outcome)
}

/// Move a file, falling back to copy-and-delete across volumes.
fn move_file(from: &Path, to: &Path) -> Result<(), String> {
    if to.exists() {
        return Err(format!("{} already exists", to.display()));
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    }
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(rename_error) => {
            fs::copy(from, to).map_err(|error| {
                format!(
                    "Could not move {}: {rename_error} / {error}",
                    from.display()
                )
            })?;
            fs::remove_file(from)
                .map_err(|error| format!("Copied but could not remove the original: {error}"))?;
            Ok(())
        }
    }
}

fn journal_path() -> Option<PathBuf> {
    crate::data_dir().map(|dir| dir.join("organizer-undo.json"))
}

fn save_journal(path: &Path, journal: &OrganizeJournal) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(journal)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, text)?;
    fs::rename(&temp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dfe_core::organize::{OrganizerRule, RuleAction, build_plan, rule::RuleConditions};

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dfe-organize-{name}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn rule(action: RuleAction) -> OrganizerRule {
        OrganizerRule {
            id: 1,
            name: "test".to_string(),
            enabled: true,
            conditions: RuleConditions::default(),
            action,
        }
    }

    #[test]
    fn apply_moves_and_renames_then_undo_puts_everything_back() {
        let dir = scratch("roundtrip");
        let first = dir.join("a.txt");
        let second = dir.join("b.txt");
        fs::write(&first, b"a").unwrap();
        fs::write(&second, b"b").unwrap();
        let inputs = collect_inputs(&dir.to_string_lossy()).unwrap();
        assert_eq!(inputs.len(), 2);
        let plan = build_plan(
            &dir.to_string_lossy(),
            &inputs,
            &[rule(RuleAction::MoveToTemplate("{kind}".to_string()))],
            0,
        );
        assert_eq!(plan.summary.ready, 2);
        let journal = dir.join("journal.json");
        let outcome = apply_plan_to(&plan, Some(&journal));
        assert_eq!(outcome.moved, 2);
        assert!(dir.join("document").join("a.txt").exists());
        assert!(dir.join("document").join("b.txt").exists());
        assert!(!first.exists());

        let undo = undo_from(&journal).unwrap();
        assert_eq!(undo.restored, 2);
        assert!(first.exists());
        assert!(second.exists());
        assert!(!journal.exists());
    }

    #[test]
    fn a_second_apply_replaces_the_undo_journal() {
        let dir = scratch("replace");
        fs::write(dir.join("a.txt"), b"a").unwrap();
        let inputs = collect_inputs(&dir.to_string_lossy()).unwrap();
        let plan = build_plan(
            &dir.to_string_lossy(),
            &inputs,
            &[rule(RuleAction::MoveToTemplate("one".to_string()))],
            0,
        );
        let journal = dir.join("journal.json");
        apply_plan_to(&plan, Some(&journal));
        let saved = fs::read_to_string(&journal).unwrap();
        assert!(saved.contains("one"));
    }

    #[test]
    fn apply_moves_swaps_names_and_undo_swaps_them_back() {
        let dir = scratch("swap");
        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        fs::write(&a, b"a").unwrap();
        fs::write(&b, b"b").unwrap();
        let journal = dir.join("journal.json");
        let pairs = vec![
            (
                a.to_string_lossy().to_string(),
                b.to_string_lossy().to_string(),
            ),
            (
                b.to_string_lossy().to_string(),
                a.to_string_lossy().to_string(),
            ),
        ];
        let outcome = apply_moves_to(&pairs, Some(&journal));
        assert_eq!(outcome.moved, 2);
        assert_eq!(fs::read_to_string(&a).unwrap(), "b");
        assert_eq!(fs::read_to_string(&b).unwrap(), "a");
        let undo = undo_from(&journal).unwrap();
        assert_eq!(undo.restored, 2);
        assert_eq!(fs::read_to_string(&a).unwrap(), "a");
        assert_eq!(fs::read_to_string(&b).unwrap(), "b");
        assert!(!journal.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn undo_refuses_when_the_original_name_is_taken_again() {
        let dir = scratch("conflict");
        let original = dir.join("a.txt");
        fs::write(&original, b"a").unwrap();
        let inputs = collect_inputs(&dir.to_string_lossy()).unwrap();
        let plan = build_plan(
            &dir.to_string_lossy(),
            &inputs,
            &[rule(RuleAction::MoveToTemplate("moved".to_string()))],
            0,
        );
        let journal = dir.join("journal.json");
        apply_plan_to(&plan, Some(&journal));
        fs::write(&original, b"new file").unwrap();
        let undo = undo_from(&journal).unwrap();
        assert_eq!(undo.restored, 0);
        assert_eq!(undo.failed.len(), 1);
        assert!(journal.exists(), "the failed entry waits for a retry");
    }
}
