//! Deep Clean engine: data-driven rules, per-rule measured scans, guarded
//! execution and the job file handed to the short-lived elevated worker.

pub mod actions;
pub mod guards;
pub mod sqlite;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::cleanup::CleanProgress;
use actions::Action;

/// What a rule's actions found during a scan. `needs_admin` marks rules that
/// touched an access-denied path, so the job runner can hand them to the
/// elevated worker instead of failing them.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RuleScan {
    pub items: u64,
    pub size: u64,
    pub locked: u64,
    pub denied: u64,
    pub needs_admin: bool,
    pub notes: Vec<String>,
    pub applicable: bool,
}

impl RuleScan {
    pub fn merge(&mut self, other: &RuleScan) {
        self.items = self.items.saturating_add(other.items);
        self.size = self.size.saturating_add(other.size);
        self.locked = self.locked.saturating_add(other.locked);
        self.denied = self.denied.saturating_add(other.denied);
        self.needs_admin |= other.needs_admin;
        self.notes.extend(other.notes.iter().cloned());
        self.applicable |= other.applicable;
    }
}

/// One cleaner rule. The built-in rules live in `cleaners.json`; user rules
/// and BleachBit imports use the same shape.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rule {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub description: String,
    /// Selected by Recommended and the default Deep Clean selection.
    #[serde(default)]
    pub safe: bool,
    /// Presence probes. The rule is hidden unless at least one exists.
    #[serde(default)]
    pub requires: Vec<String>,
    #[serde(default)]
    pub actions: Vec<Action>,
}

impl Rule {
    /// Measure only, never changes anything.
    pub fn scan(&self, exclusions: &[String]) -> RuleScan {
        let mut out = RuleScan::default();
        for action in &self.actions {
            out.merge(&action.scan(exclusions));
        }
        out
    }

    /// Run every action in the rule with `exclusions`. The scan flag is kept
    /// false: the runner cancels *between* rules so a rule never stops half
    /// way through.
    pub fn execute(
        &self,
        exclusions: &[String],
        progress: &CleanProgress,
        cancel: &AtomicBool,
    ) -> RuleOutcome {
        let mut outcome = RuleOutcome {
            id: self.id.clone(),
            name: self.name.clone(),
            ..RuleOutcome::default()
        };
        let removed_before = progress.removed.load(Ordering::Relaxed);
        for action in &self.actions {
            let (freed, failed) = action.execute(exclusions, progress, cancel);
            outcome.freed = outcome.freed.saturating_add(freed);
            outcome.failed = outcome.failed.saturating_add(failed);
        }
        outcome.removed = progress
            .removed
            .load(Ordering::Relaxed)
            .saturating_sub(removed_before);
        outcome
    }
}

/// A rule with its measured scan, as shown on the Junk Cleaner page.
#[derive(Debug, Clone)]
pub struct ScannedRule {
    pub rule: Rule,
    pub scan: RuleScan,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RuleOutcome {
    pub id: String,
    pub name: String,
    pub freed: u64,
    pub removed: u64,
    pub failed: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CleanOutcome {
    pub freed: u64,
    pub removed: u64,
    pub failed: u64,
    pub rules: Vec<RuleOutcome>,
}

impl CleanOutcome {
    pub fn merge(&mut self, other: CleanOutcome) {
        self.freed = self.freed.saturating_add(other.freed);
        self.removed = self.removed.saturating_add(other.removed);
        self.failed = self.failed.saturating_add(other.failed);
        self.rules.extend(other.rules);
    }
}

/// Live state of a scan or clean job: shared progress counters, the cancel
/// flag and which rule is running now.
#[derive(Clone)]
pub struct JobStatus {
    pub progress: CleanProgress,
    pub cancel: Arc<AtomicBool>,
    pub current: Arc<Mutex<Option<String>>>,
    pub rule_index: Arc<AtomicU64>,
    pub rule_count: Arc<AtomicU64>,
}

impl Default for JobStatus {
    fn default() -> Self {
        Self {
            progress: CleanProgress::default(),
            cancel: Arc::new(AtomicBool::new(false)),
            current: Arc::new(Mutex::new(None)),
            rule_index: Arc::new(AtomicU64::new(0)),
            rule_count: Arc::new(AtomicU64::new(0)),
        }
    }
}

impl JobStatus {
    pub fn new(total: u64) -> Self {
        let status = Self::default();
        status.progress.total.store(total, Ordering::Relaxed);
        status
    }

    pub fn set_current(&self, index: u64, count: u64, name: &str) {
        self.rule_index.store(index, Ordering::Relaxed);
        self.rule_count.store(count, Ordering::Relaxed);
        *self
            .current
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(name.to_string());
    }

    pub fn clear_current(&self) {
        *self
            .current
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = None;
    }

    pub fn current_name(&self) -> Option<String> {
        self.current
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

// ---------------------------------------------------------------- rules

const BUILTIN_RULES: &str = include_str!("cleaners.json");

/// The rules shipped inside the binary.
pub fn builtin_rules() -> Vec<Rule> {
    parse_rules(BUILTIN_RULES)
}

fn parse_rules(text: &str) -> Vec<Rule> {
    // Accept either a bare array or `{ "rules": [...] }`.
    if let Ok(rules) = serde_json::from_str::<Vec<Rule>>(text) {
        return rules;
    }
    #[derive(Deserialize)]
    struct Wrapper {
        rules: Vec<Rule>,
    }
    serde_json::from_str::<Wrapper>(text)
        .map(|wrapper| wrapper.rules)
        .unwrap_or_default()
}

pub fn user_rules_path() -> Option<PathBuf> {
    crate::data_dir().map(|dir| dir.join("clean_rules.json"))
}

/// Custom rules saved by the user (custom locations and BleachBit imports).
pub fn load_user_rules() -> Vec<Rule> {
    let Some(path) = user_rules_path() else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    parse_rules(&text)
}

pub fn save_user_rules(rules: &[Rule]) -> Result<(), String> {
    let path = user_rules_path().ok_or("No local data directory")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let text = serde_json::to_string_pretty(rules).map_err(|error| error.to_string())?;
    std::fs::write(path, text).map_err(|error| error.to_string())
}

/// Built-in rules followed by the user's own rules, dropping duplicate ids.
pub fn load_all_rules() -> Vec<Rule> {
    let mut rules = builtin_rules();
    for rule in load_user_rules() {
        if rules.iter().any(|existing| existing.id == rule.id) {
            continue;
        }
        rules.push(rule);
    }
    rules
}

/// True when the software a rule belongs to is present. Rules without
/// `requires` are always present.
pub fn rule_present(rule: &Rule) -> bool {
    rule.requires.is_empty()
        || rule
            .requires
            .iter()
            .any(|requirement| requirement_met(requirement))
}

fn requirement_met(requirement: &str) -> bool {
    let expanded = actions::expand_variables(requirement.trim());
    if expanded.is_empty() {
        return false;
    }
    let upper = expanded.to_ascii_uppercase();
    if upper.starts_with("HKCU\\") || upper.starts_with("HKLM\\") {
        return registry_present(&expanded);
    }
    !actions::expand_glob(&expanded).is_empty()
}

#[cfg(windows)]
fn registry_present(key: &str) -> bool {
    use winreg::enums::KEY_READ;
    let Some((hive, rest)) = key.split_once('\\') else {
        return false;
    };
    let root = match hive.to_ascii_uppercase().as_str() {
        "HKCU" => winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER),
        "HKLM" => winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE),
        _ => return false,
    };
    root.open_subkey_with_flags(rest.trim_end_matches('\\'), KEY_READ)
        .is_ok()
}

#[cfg(not(windows))]
fn registry_present(_key: &str) -> bool {
    false
}

/// Rules whose software is installed, in file order.
pub fn available_rules() -> Vec<Rule> {
    load_all_rules().into_iter().filter(rule_present).collect()
}

// ---------------------------------------------------------------- user rules

fn fnv1a(text: &str) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Turn a user-chosen folder or file pattern into an Advanced rule.
pub fn custom_location_rule(path: &str, label: Option<&str>) -> Rule {
    let trimmed = path.trim();
    let name = label
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            trimmed
                .replace('\\', "/")
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .filter(|part| !part.is_empty())
                .unwrap_or(trimmed)
                .to_string()
        });
    Rule {
        id: format!("custom-{:016x}", fnv1a(&trimmed.to_lowercase())),
        name,
        category: "custom".to_string(),
        description: trimmed.to_string(),
        safe: false,
        requires: Vec::new(),
        actions: vec![Action::Delete {
            paths: vec![trimmed.to_string()],
        }],
    }
}

/// Save a custom location as a user rule. Replaces a rule with the same id.
pub fn add_custom_location(path: &str, label: Option<&str>) -> Result<Rule, String> {
    if path.trim().is_empty() {
        return Err("Enter a folder or file pattern".to_string());
    }
    let rule = custom_location_rule(path, label);
    let mut rules = load_user_rules();
    rules.retain(|existing| existing.id != rule.id);
    rules.push(rule.clone());
    save_user_rules(&rules)?;
    Ok(rule)
}

pub fn remove_user_rule(id: &str) -> Result<(), String> {
    let mut rules = load_user_rules();
    let before = rules.len();
    rules.retain(|rule| rule.id != id);
    if rules.len() == before {
        return Ok(());
    }
    save_user_rules(&rules)
}

fn xml_unescape(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn tag_attr(tag: &str, name: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let needle = format!("{name}={quote}");
        if let Some(start) = tag.find(&needle) {
            let rest = &tag[start + needle.len()..];
            let end = rest.find(quote)?;
            return Some(xml_unescape(&rest[..end]));
        }
    }
    None
}

fn bleachbit_path(path: &str) -> Option<String> {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed.contains("$(") || trimmed.contains('$') {
        return None;
    }
    let path = if let Some(rest) = trimmed.strip_prefix("~/") {
        format!("%USERPROFILE%/{rest}")
    } else {
        trimmed.to_string()
    };
    Some(path)
}

/// Translate a BleachBit cleaner XML document into rules. Only `delete` and
/// `shred` actions with concrete paths are imported; anything needing
/// BleachBit's own runtime variables is skipped rather than guessed at.
pub fn import_bleachbit(xml: &str) -> Vec<Rule> {
    let mut rules = Vec::new();
    let mut cleaner_id = String::new();
    let mut cleaner_label = String::new();
    let mut option_id = String::new();
    let mut option_label = String::new();
    let mut paths: Vec<String> = Vec::new();
    let mut in_cleaner = false;
    let mut in_option = false;
    let mut rest = xml;

    while let Some(start) = rest.find('<') {
        let after = &rest[start..];
        let Some(end) = after.find('>') else {
            break;
        };
        let raw_tag = &after[..=end];
        rest = &after[end + 1..];
        let closing = raw_tag.starts_with("</");
        let name: String = raw_tag[if closing { 2 } else { 1 }..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-' || *c == ':')
            .collect::<String>()
            .to_ascii_lowercase();

        if name == "cleaner" && !closing {
            in_cleaner = true;
            cleaner_id = tag_attr(raw_tag, "id").unwrap_or_default();
            cleaner_label = cleaner_id.clone();
            rest = &after[end + 1..];
        } else if name == "cleaner" && closing {
            in_cleaner = false;
            cleaner_id.clear();
            cleaner_label.clear();
        } else if name == "option" && !closing && in_cleaner {
            in_option = true;
            option_id = tag_attr(raw_tag, "id").unwrap_or_default();
            option_label = option_id.clone();
            paths.clear();
        } else if name == "option" && closing && in_option {
            if !paths.is_empty() && !cleaner_id.is_empty() && !option_id.is_empty() {
                rules.push(Rule {
                    id: format!("bleachbit-{cleaner_id}-{option_id}"),
                    name: format!("{cleaner_label}: {option_label}"),
                    category: "imported".to_string(),
                    description: String::new(),
                    safe: false,
                    requires: Vec::new(),
                    actions: vec![Action::Delete {
                        paths: std::mem::take(&mut paths),
                    }],
                });
            }
            in_option = false;
            option_id.clear();
            option_label.clear();
            paths.clear();
        } else if name == "action" && !closing && in_option {
            let command = tag_attr(raw_tag, "command").unwrap_or_default();
            if command.eq_ignore_ascii_case("delete") || command.eq_ignore_ascii_case("shred") {
                if let Some(path) = tag_attr(raw_tag, "path").and_then(|path| bleachbit_path(&path))
                {
                    paths.push(path);
                }
            }
        } else if name == "label" && !closing {
            if let Some(close) = rest.find("</label>") {
                let text = xml_unescape(rest[..close].trim());
                let advance = close + "</label>".len();
                rest = &rest[advance..];
                if in_option {
                    if !text.is_empty() {
                        option_label = text;
                    }
                } else if in_cleaner && !text.is_empty() {
                    cleaner_label = text;
                }
            }
        }
    }
    rules
}

/// Import BleachBit rules and append them to the user's rule file.
pub fn import_bleachbit_into_user_rules(xml: &str) -> Result<usize, String> {
    let imported = import_bleachbit(xml);
    if imported.is_empty() {
        return Ok(0);
    }
    let mut rules = load_user_rules();
    let count = imported.len();
    for rule in imported {
        rules.retain(|existing| existing.id != rule.id);
        rules.push(rule);
    }
    save_user_rules(&rules)?;
    Ok(count)
}

pub fn import_bleachbit_file(path: &Path) -> Result<usize, String> {
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    import_bleachbit_into_user_rules(&text)
}

// ---------------------------------------------------------------- scanning

/// Exclusions the user has added; always layered on top of the built-in
/// guards, never replacing them.
pub fn user_exclusions() -> Vec<String> {
    guards::user_exclusions()
}

pub fn set_user_exclusions(lines: &[String]) -> Result<(), String> {
    guards::set_user_exclusions(lines)
}

/// Scan each rule, measuring sizes and locked/denied counts. Cancel is
/// checked between rules.
pub fn scan_rules(rules: &[Rule], cancel: &AtomicBool) -> Vec<ScannedRule> {
    let exclusions = guards::user_exclusions();
    scan_rules_with_exclusions(rules, &exclusions, cancel)
}

fn scan_rules_with_exclusions(
    rules: &[Rule],
    exclusions: &[String],
    cancel: &AtomicBool,
) -> Vec<ScannedRule> {
    let mut out = Vec::new();
    for rule in rules {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let scan = rule.scan(exclusions);
        out.push(ScannedRule {
            rule: rule.clone(),
            scan,
        });
    }
    out
}

/// Load the installed-software rules and scan them in one call.
pub fn scan_available(cancel: &AtomicBool) -> Vec<ScannedRule> {
    let rules = available_rules();
    scan_rules(&rules, cancel)
}

// ---------------------------------------------------------------- cleaning

/// Execute `rules` in order. Cancel between rules: the current rule finishes
/// so a rule is never left half applied.
pub fn execute_rules(rules: &[Rule], status: &JobStatus) -> CleanOutcome {
    let exclusions = guards::user_exclusions();
    execute_rules_with_exclusions(rules, &exclusions, status)
}

fn execute_rules_with_exclusions(
    rules: &[Rule],
    exclusions: &[String],
    status: &JobStatus,
) -> CleanOutcome {
    let mut outcome = CleanOutcome::default();
    // A rule always runs to completion, so the cancel flag stays false inside
    // actions; cancellation is checked between rules below.
    let no_cancel = AtomicBool::new(false);
    let count = rules.len() as u64;
    status.rule_count.store(count, Ordering::Relaxed);
    for (index, rule) in rules.iter().enumerate() {
        if status.is_cancelled() {
            break;
        }
        status.set_current(index as u64, count, &rule.name);
        let rule_outcome = rule.execute(exclusions, &status.progress, &no_cancel);
        outcome.freed = outcome.freed.saturating_add(rule_outcome.freed);
        outcome.removed = outcome.removed.saturating_add(rule_outcome.removed);
        outcome.failed = outcome.failed.saturating_add(rule_outcome.failed);
        outcome.rules.push(rule_outcome);
    }
    status.clear_current();
    status.rule_index.store(count, Ordering::Relaxed);
    outcome
}

// ---------------------------------------------------------------- elevated worker

/// Job description handed to `--clean-worker`. Guards are computed by the
/// unelevated parent and travel with the job, so the elevated side cannot
/// drift from what the confirm screen promised.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerJob {
    pub rules: Vec<Rule>,
    pub exclusions: Vec<String>,
}

pub fn write_worker_job(path: &Path, rules: &[Rule], exclusions: &[String]) -> Result<(), String> {
    let job = WorkerJob {
        rules: rules.to_vec(),
        exclusions: exclusions.to_vec(),
    };
    let text = serde_json::to_string(&job).map_err(|error| error.to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(path, text).map_err(|error| error.to_string())
}

pub fn read_worker_job(path: &Path) -> Result<WorkerJob, String> {
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    serde_json::from_str(&text).map_err(|error| error.to_string())
}

/// Run a worker job and write its outcome JSON to `out_path`.
pub fn run_worker_job(job_path: &Path, out_path: &Path) -> Result<CleanOutcome, String> {
    let job = read_worker_job(job_path)?;
    let status = JobStatus::default();
    let outcome = execute_rules_with_exclusions(&job.rules, &job.exclusions, &status);
    let text = serde_json::to_string(&outcome).map_err(|error| error.to_string())?;
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(out_path, text).map_err(|error| error.to_string())?;
    Ok(outcome)
}

/// Read the outcome an elevated `--clean-worker` wrote.
pub fn read_worker_outcome(path: &Path) -> Result<CleanOutcome, String> {
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    serde_json::from_str(&text).map_err(|error| error.to_string())
}

/// Wipe the free space of the volume holding `root` and record how many bytes
/// were written in `out_path`. Used by the `--clean-wipe` helper.
pub fn wipe_free_space_worker(root: &str, out_path: &Path) -> Result<u64, String> {
    let progress = CleanProgress::default();
    let cancel = AtomicBool::new(false);
    let written = actions::wipe_free_space(Path::new(root), &progress, &cancel)?;
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(out_path, written.to_string()).map_err(|error| error.to_string())?;
    Ok(written)
}

/// The running app a rule's files belong to, if any, so the UI can warn that
/// closing it will let the clean finish.
pub fn rule_running_app(rule: &Rule) -> Option<&'static str> {
    let id = rule.id.as_str();
    if id.starts_with("chrome") {
        Some("Chrome")
    } else if id.starts_with("edge") {
        Some("Edge")
    } else if id.starts_with("brave") {
        Some("Brave")
    } else if id.starts_with("firefox") {
        Some("Firefox")
    } else if id.starts_with("discord") {
        Some("Discord")
    } else if id.starts_with("slack") {
        Some("Slack")
    } else if id.starts_with("teams") {
        Some("Teams")
    } else if id.starts_with("vscode") {
        Some("VS Code")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("dfe-clean-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn bundled_rules_parse_with_unique_ids_and_actions() {
        let rules = builtin_rules();
        assert!(
            rules.len() >= 30,
            "expected a useful starter set, got {}",
            rules.len()
        );
        let mut ids: Vec<&str> = rules.iter().map(|rule| rule.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), rules.len(), "rule ids must be unique");
        for rule in &rules {
            assert!(!rule.actions.is_empty(), "{} has no actions", rule.id);
            assert!(!rule.category.is_empty(), "{} has no category", rule.id);
        }
        let categories: std::collections::BTreeSet<&str> =
            rules.iter().map(|rule| rule.category.as_str()).collect();
        assert!(categories.contains("system"));
        assert!(categories.contains("browsers"));
        assert!(categories.contains("dev"));
    }

    #[test]
    fn rules_without_their_software_are_hidden() {
        let root = scratch("presence");
        let present = Rule {
            id: "probe-present".to_string(),
            name: "Present".to_string(),
            category: "custom".to_string(),
            description: String::new(),
            safe: false,
            requires: vec![root.to_string_lossy().to_string()],
            actions: vec![],
        };
        let missing = Rule {
            id: "probe-missing".to_string(),
            requires: vec![format!("{}\\does-not-exist", root.display())],
            ..present.clone()
        };
        let always = Rule {
            id: "probe-always".to_string(),
            requires: vec![],
            ..present.clone()
        };
        assert!(rule_present(&present));
        assert!(!rule_present(&missing));
        assert!(rule_present(&always));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_delete_rule_is_measured_and_executed_through_the_job() {
        let root = scratch("execute");
        let cache = root.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("a.bin"), vec![7u8; 128]).unwrap();
        std::fs::write(cache.join("b.bin"), vec![7u8; 64]).unwrap();
        let rule = Rule {
            id: "test-delete".to_string(),
            name: "Test cache".to_string(),
            category: "system".to_string(),
            description: String::new(),
            safe: true,
            requires: vec![],
            actions: vec![Action::Delete {
                paths: vec![format!("{}\\*", cache.display())],
            }],
        };
        let scan = rule.scan(&[]);
        assert_eq!(scan.items, 2);
        assert_eq!(scan.size, 192);
        assert!(scan.applicable);
        let status = JobStatus::new(scan.size);
        let outcome = execute_rules(std::slice::from_ref(&rule), &status);
        assert_eq!(outcome.freed, 192);
        assert_eq!(outcome.failed, 0);
        assert_eq!(outcome.removed, 2);
        assert_eq!(outcome.rules.len(), 1);
        assert_eq!(status.progress.freed.load(Ordering::Relaxed), 192);
        assert!(cache.is_dir());
        assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn worker_job_roundtrips_and_writes_outcome() {
        let root = scratch("worker");
        let target = root.join("gone.bin");
        std::fs::write(&target, vec![1u8; 40]).unwrap();
        let rule = Rule {
            id: "worker-delete".to_string(),
            name: "Worker delete".to_string(),
            category: "custom".to_string(),
            description: String::new(),
            safe: false,
            requires: vec![],
            actions: vec![Action::Delete {
                paths: vec![target.to_string_lossy().to_string()],
            }],
        };
        let job_path = root.join("job.json");
        let out_path = root.join("out.json");
        write_worker_job(&job_path, std::slice::from_ref(&rule), &[]).unwrap();
        let outcome = run_worker_job(&job_path, &out_path).unwrap();
        assert_eq!(outcome.freed, 40);
        assert!(!target.exists());
        let written: CleanOutcome =
            serde_json::from_str(&std::fs::read_to_string(&out_path).unwrap()).unwrap();
        assert_eq!(written.freed, 40);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn custom_locations_become_advanced_rules() {
        let rule = custom_location_rule(r"C:\Some\Cache\*", None);
        assert!(rule.id.starts_with("custom-"));
        assert_eq!(rule.name, "*");
        assert_eq!(rule.category, "custom");
        assert!(!rule.safe);
        assert!(rule.requires.is_empty());
        assert_eq!(rule.actions.len(), 1);
        let named = custom_location_rule(r"C:\Some\Cache", Some("Build cache"));
        assert_eq!(named.name, "Build cache");
        let other = custom_location_rule(r"C:\Some\Cache\*", None);
        assert_ne!(other.id, named.id);
    }

    #[test]
    fn bleachbit_imports_concrete_delete_actions_only() {
        let xml = r#"
        <cleaner id="demo">
          <label>Demo App</label>
          <option id="cache">
            <label>Cache files</label>
            <action command="delete" search="walk.files" path="~/.cache/demo/cache/*"/>
            <action command="delete" search="walk.files" path="$(profile)s/History"/>
            <action command="truncate" search="glob" path="~/.cache/demo/log.txt"/>
          </option>
          <option id="shred">
            <label>Shredded</label>
            <action command="shred" search="glob" path="%APPDATA%/Demo/temp.dat"/>
          </option>
          <option id="empty">
            <label>Nothing</label>
          </option>
        </cleaner>"#;
        let rules = import_bleachbit(xml);
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].id, "bleachbit-demo-cache");
        assert_eq!(rules[0].name, "Demo App: Cache files");
        match &rules[0].actions[0] {
            Action::Delete { paths } => {
                assert_eq!(
                    paths,
                    &vec!["%USERPROFILE%/.cache/demo/cache/*".to_string()]
                )
            }
            other => panic!("unexpected action {other:?}"),
        }
        assert!(!rules[0].safe);
        match &rules[1].actions[0] {
            Action::Delete { paths } => {
                assert_eq!(paths, &vec!["%APPDATA%/Demo/temp.dat".to_string()])
            }
            other => panic!("unexpected action {other:?}"),
        }
    }
}
