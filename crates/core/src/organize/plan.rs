//! Build a dry-run plan: which file matches which rule, where it would go,
//! and every reason a step is refused. Nothing is executed here.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::rule::{FileFacts, OrganizerRule, RuleAction, expand_template};
use super::safety::target_problem;
use super::summary::PlanSummary;

/// One file offered to the planner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrganizeInput {
    pub path: String,
    pub size: u64,
    pub modified_ms: Option<u64>,
}

impl OrganizeInput {
    pub fn new(path: impl Into<String>, size: u64, modified_ms: Option<u64>) -> Self {
        Self {
            path: path.into(),
            size,
            modified_ms,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanAction {
    Move,
    Rename,
    Recycle,
}

impl PlanAction {
    pub fn label(self) -> &'static str {
        match self {
            PlanAction::Move => "Move",
            PlanAction::Rename => "Rename",
            PlanAction::Recycle => "Recycle",
        }
    }
}

/// One file's fate. `target` is `None` for Recycle Bin steps.
#[derive(Debug, Clone)]
pub struct PlanStep {
    pub source: String,
    pub target: Option<String>,
    pub rule_index: usize,
    pub rule_name: String,
    pub action: PlanAction,
    /// Why this step cannot run, when it cannot.
    pub problem: Option<String>,
}

impl PlanStep {
    pub fn ready(&self) -> bool {
        self.problem.is_none()
    }
}

/// The whole dry run, ready to show before Apply.
#[derive(Debug, Clone, Default)]
pub struct OrganizePlan {
    pub root: String,
    pub steps: Vec<PlanStep>,
    /// Files no rule matched, with the path.
    pub unmatched: Vec<String>,
    pub summary: PlanSummary,
    /// Rule-level problems (a bad template, an empty destination).
    pub warnings: Vec<String>,
}

impl OrganizePlan {
    pub fn has_ready_steps(&self) -> bool {
        self.steps.iter().any(PlanStep::ready)
    }
}

/// Match every input against the first enabled rule that fits and compute its
/// target. Collisions inside the plan and against the disk are refused, never
/// resolved by overwriting.
pub fn build_plan(
    root: &str,
    inputs: &[OrganizeInput],
    rules: &[OrganizerRule],
    now_ms: u64,
) -> OrganizePlan {
    let root_path = PathBuf::from(root);
    let mut plan = OrganizePlan {
        root: root.to_string(),
        ..Default::default()
    };
    let mut claimed: HashSet<String> = HashSet::new();

    for input in inputs {
        let source = PathBuf::from(&input.path);
        if source.is_dir() {
            continue;
        }
        let facts = FileFacts::from_path(&source, input.size, input.modified_ms);
        let Some((rule_index, rule)) = rules
            .iter()
            .enumerate()
            .find(|(_, rule)| rule.matches(&facts, now_ms))
        else {
            plan.unmatched.push(input.path.clone());
            plan.summary.unmatched += 1;
            continue;
        };
        plan.summary.matched += 1;

        let (target, action) = match &rule.action {
            RuleAction::Recycle => (None, PlanAction::Recycle),
            RuleAction::MoveTo(folder) => {
                let folder = folder.trim();
                if folder.is_empty() {
                    plan.warnings.push(format!(
                        "{}: the destination folder is empty",
                        rule.display_name(rule_index)
                    ));
                    (None, PlanAction::Move)
                } else {
                    let folder = Path::new(folder);
                    let folder = if folder.is_absolute() {
                        folder.to_path_buf()
                    } else {
                        root_path.join(folder)
                    };
                    (Some(folder.join(&facts.name)), PlanAction::Move)
                }
            }
            RuleAction::MoveToTemplate(template) => {
                match expand_template(template, &facts, input.modified_ms) {
                    Ok(expanded) if !expanded.is_empty() => (
                        Some(root_path.join(expanded).join(&facts.name)),
                        PlanAction::Move,
                    ),
                    Ok(_) => {
                        plan.warnings.push(format!(
                            "{}: the template is empty",
                            rule.display_name(rule_index)
                        ));
                        (None, PlanAction::Move)
                    }
                    Err(error) => {
                        plan.warnings
                            .push(format!("{}: {error}", rule.display_name(rule_index)));
                        (None, PlanAction::Move)
                    }
                }
            }
            RuleAction::RenameTemplate(template) => {
                match expand_template(template, &facts, input.modified_ms) {
                    Ok(expanded) if !expanded.is_empty() => {
                        let mut name = expanded;
                        if Path::new(&name).extension().is_none() && !facts.extension.is_empty() {
                            name.push('.');
                            name.push_str(&facts.extension);
                        }
                        let parent = source.parent().map(Path::to_path_buf).unwrap_or_default();
                        (Some(parent.join(name)), PlanAction::Rename)
                    }
                    Ok(_) => {
                        plan.warnings.push(format!(
                            "{}: the template is empty",
                            rule.display_name(rule_index)
                        ));
                        (None, PlanAction::Rename)
                    }
                    Err(error) => {
                        plan.warnings
                            .push(format!("{}: {error}", rule.display_name(rule_index)));
                        (None, PlanAction::Rename)
                    }
                }
            }
        };

        let mut problem = None;
        if let Some(target) = &target {
            let must_stay = matches!(rule.action, RuleAction::MoveToTemplate(_));
            problem = target_problem(root, &input.path, target, must_stay);
            if problem.is_none() && target.exists() {
                problem = Some("A file with that name already exists".to_string());
            }
            let key = target.to_string_lossy().to_lowercase();
            if problem.is_none() && claimed.contains(&key) {
                problem = Some("Another file in this plan already targets it".to_string());
            }
            if problem.is_none() {
                claimed.insert(key);
            }
        }

        let step = PlanStep {
            source: input.path.clone(),
            target: target.map(|target| target.to_string_lossy().to_string()),
            rule_index,
            rule_name: rule.display_name(rule_index),
            action,
            problem,
        };
        match (step.ready(), step.action) {
            (true, PlanAction::Move) => plan.summary.moves += 1,
            (true, PlanAction::Rename) => plan.summary.renames += 1,
            (true, PlanAction::Recycle) => plan.summary.recycled += 1,
            (false, _) => plan.summary.conflicts += 1,
        }
        if step.ready() {
            plan.summary.ready += 1;
            plan.summary.bytes += input.size;
        }
        plan.steps.push(step);
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organize::rule::{FileKind, RuleConditions};

    fn rule(id: u64, action: RuleAction) -> OrganizerRule {
        OrganizerRule {
            id,
            name: format!("rule {id}"),
            enabled: true,
            conditions: RuleConditions::default(),
            action,
        }
    }

    fn input(path: &str) -> OrganizeInput {
        OrganizeInput::new(path, 10, Some(0))
    }

    #[test]
    fn the_first_matching_rule_wins() {
        let rules = vec![
            OrganizerRule {
                conditions: RuleConditions {
                    extensions: "png".to_string(),
                    ..Default::default()
                },
                ..rule(1, RuleAction::MoveToTemplate("pictures".to_string()))
            },
            rule(2, RuleAction::MoveToTemplate("everything".to_string())),
        ];
        let plan = build_plan(
            r"C:\Work",
            &[input(r"C:\Work\a.png"), input(r"C:\Work\b.txt")],
            &rules,
            0,
        );
        assert_eq!(plan.steps.len(), 2);
        assert_eq!(plan.steps[0].rule_index, 0);
        assert_eq!(plan.steps[1].rule_index, 1);
        assert_eq!(plan.summary.moves, 2);
        assert_eq!(plan.summary.ready, 2);
    }

    #[test]
    fn template_targets_are_under_the_root() {
        let rules = vec![rule(
            1,
            RuleAction::MoveToTemplate("{kind}\\{name}".to_string()),
        )];
        let plan = build_plan(r"C:\Work", &[input(r"C:\Work\a.png")], &rules, 0);
        let target = plan.steps[0].target.clone().unwrap();
        assert!(Path::new(&target).starts_with(r"C:\Work"));
        assert!(target.ends_with(r"image\a\a.png"), "{target}");
    }

    #[test]
    fn rename_keeps_the_extension_when_the_template_has_none() {
        let rules = vec![rule(
            1,
            RuleAction::RenameTemplate("{name}-sorted".to_string()),
        )];
        let plan = build_plan(r"C:\Work", &[input(r"C:\Work\a.png")], &rules, 0);
        assert_eq!(
            plan.steps[0].target.as_deref(),
            Some(r"C:\Work\a-sorted.png")
        );
    }

    #[test]
    fn duplicate_targets_are_refused_not_merged() {
        let rules = vec![rule(1, RuleAction::RenameTemplate("same".to_string()))];
        let plan = build_plan(
            r"C:\Work",
            &[input(r"C:\Work\a.txt"), input(r"C:\Work\b.txt")],
            &rules,
            0,
        );
        assert_eq!(plan.summary.ready, 1);
        assert_eq!(plan.summary.conflicts, 1);
        assert!(plan.steps[1].problem.is_some());
    }

    #[test]
    fn a_bad_template_is_a_warning_and_not_a_step() {
        let rules = vec![rule(1, RuleAction::MoveToTemplate("{nope}".to_string()))];
        let plan = build_plan(r"C:\Work", &[input(r"C:\Work\a.txt")], &rules, 0);
        assert_eq!(plan.steps.len(), 1);
        assert!(plan.steps[0].target.is_none());
        assert_eq!(plan.warnings.len(), 1);
    }

    #[test]
    fn an_existing_file_on_disk_is_a_conflict() {
        let dir = std::env::temp_dir().join(format!("dfe-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a-sorted.png"), b"taken").unwrap();
        let source = dir.join("a.png");
        std::fs::write(&source, b"x").unwrap();
        let rules = vec![rule(1, RuleAction::RenameTemplate("a-sorted".to_string()))];
        let plan = build_plan(
            &dir.to_string_lossy(),
            &[input(&source.to_string_lossy())],
            &rules,
            0,
        );
        assert_eq!(plan.summary.ready, 0);
        assert_eq!(plan.summary.conflicts, 1);
        assert!(
            plan.steps[0]
                .problem
                .as_deref()
                .unwrap()
                .contains("already exists")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unmatched_files_are_listed() {
        let rules = vec![OrganizerRule {
            conditions: RuleConditions {
                kind: Some(FileKind::Image),
                ..Default::default()
            },
            ..rule(1, RuleAction::Recycle)
        }];
        let plan = build_plan(r"C:\Work", &[input(r"C:\Work\a.txt")], &rules, 0);
        assert_eq!(plan.unmatched, vec![r"C:\Work\a.txt".to_string()]);
        assert!(plan.steps.is_empty());
    }
}
