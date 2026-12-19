//! Bulk rename: one pattern over a selection, planned swap-safe.
//!
//! A rename may need another file's name first (`a.txt` <-> `b.txt`), so the
//! plan orders moves and parks cycles on a temporary name. The same ordering
//! runs undo and redo, which is why it is a plain function over pairs.

use std::collections::HashSet;
use std::path::Path;

use crate::organize::rule::ymd_from_ms;
use crate::organize::safety::name_problem;

/// One file or folder offered to the bulk rename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameInput {
    pub path: String,
    pub is_dir: bool,
    pub modified_ms: Option<u64>,
    pub created_ms: Option<u64>,
}

impl RenameInput {
    pub fn new(path: impl Into<String>, is_dir: bool) -> Self {
        Self {
            path: path.into(),
            is_dir,
            modified_ms: None,
            created_ms: None,
        }
    }

    fn file_name(&self) -> &str {
        Path::new(&self.path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(&self.path)
    }

    fn stem(&self) -> String {
        Path::new(&self.path)
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_else(|| self.file_name().to_string())
    }

    fn extension(&self) -> String {
        Path::new(&self.path)
            .extension()
            .map(|extension| extension.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    }

    fn parent(&self) -> String {
        Path::new(&self.path)
            .parent()
            .map(|parent| parent.to_string_lossy().to_string())
            .unwrap_or_default()
    }
}

/// How the pattern is filled for each file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameOptions {
    /// `{name} {ext} {n} {date} {created} {parent}`.
    pub pattern: String,
    /// First number for `{n}`.
    pub start: u64,
    /// Zero-pad `{n}` to this width.
    pub padding: usize,
    /// Optional literal replacement applied to the stem first.
    pub find: String,
    pub replace: String,
}

impl Default for RenameOptions {
    fn default() -> Self {
        Self {
            pattern: "{name}".to_string(),
            start: 1,
            padding: 0,
            find: String::new(),
            replace: String::new(),
        }
    }
}

/// One move the plan runs, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameStep {
    pub from: String,
    pub to: String,
    /// Set when this step cannot run; it is then only shown in the preview.
    pub problem: Option<String>,
    /// A temporary hop that makes a swap or a cycle possible.
    pub temporary: bool,
}

impl RenameStep {
    pub fn ready(&self) -> bool {
        self.problem.is_none()
    }
}

/// The dry run shown before Apply.
#[derive(Debug, Clone, Default)]
pub struct RenamePlan {
    pub steps: Vec<RenameStep>,
    pub ready: usize,
    pub refused: usize,
    pub unchanged: usize,
}

impl RenamePlan {
    pub fn has_ready(&self) -> bool {
        self.ready > 0
    }

    pub fn summary(&self) -> String {
        let mut text = format!("{} ready to rename", self.ready);
        if self.refused > 0 {
            text.push_str(&format!(", {} refused", self.refused));
        }
        if self.unchanged > 0 {
            text.push_str(&format!(", {} unchanged", self.unchanged));
        }
        text
    }

    /// The final `from -> to` pairs of the ready steps, skipping temp hops.
    pub fn final_pairs(&self) -> Vec<(String, String)> {
        self.steps
            .iter()
            .filter(|step| step.ready() && !step.temporary)
            .map(|step| (step.from.clone(), step.to.clone()))
            .collect()
    }
}

/// Fill a pattern for one file.
pub fn expand_rename_template(
    pattern: &str,
    input: &RenameInput,
    number: u64,
    padding: usize,
) -> Result<String, String> {
    let date = |ms: Option<u64>| -> String {
        match ms {
            Some(ms) => {
                let (year, month, day) = ymd_from_ms(ms);
                format!("{year:04}-{month:02}-{day:02}")
            }
            None => String::new(),
        }
    };
    let number = if padding > 0 {
        format!("{number:0padding$}")
    } else {
        number.to_string()
    };
    let mut out = String::with_capacity(pattern.len() + 12);
    let mut characters = pattern.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '{' if characters.peek() == Some(&'{') => {
                characters.next();
                out.push('{');
            }
            '}' if characters.peek() == Some(&'}') => {
                characters.next();
                out.push('}');
            }
            '{' => {
                let mut variable = String::new();
                let mut closed = false;
                for next in characters.by_ref() {
                    if next == '}' {
                        closed = true;
                        break;
                    }
                    variable.push(next);
                }
                if !closed {
                    return Err("Unclosed { in the pattern".to_string());
                }
                let value = match variable.trim().to_lowercase().as_str() {
                    "name" => input.stem(),
                    "ext" => input.extension(),
                    "n" | "number" => number.clone(),
                    "date" => date(input.modified_ms),
                    "created" => date(input.created_ms),
                    "parent" => Path::new(&input.parent())
                        .file_name()
                        .map(|name| name.to_string_lossy().to_string())
                        .unwrap_or_default(),
                    other => return Err(format!("Unknown pattern token {{{other}}}")),
                };
                out.push_str(&value);
            }
            other => out.push(other),
        }
    }
    Ok(out.trim().to_string())
}

/// Plan a bulk rename: expand, validate, then order the moves.
pub fn build_rename_plan(inputs: &[RenameInput], options: &RenameOptions) -> RenamePlan {
    let mut plan = RenamePlan::default();
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut refused: Vec<RenameStep> = Vec::new();
    for (position, input) in inputs.iter().enumerate() {
        let mut stem = input.stem();
        if !options.find.is_empty() {
            stem = stem.replace(&options.find, &options.replace);
        }
        let renamed = RenameInput {
            path: Path::new(&input.parent())
                .join(format!("{stem}.{}", input.extension()))
                .to_string_lossy()
                .to_string(),
            ..input.clone()
        };
        let number = options.start.saturating_add(position as u64);
        let expanded =
            match expand_rename_template(&options.pattern, &renamed, number, options.padding) {
                Ok(expanded) => expanded,
                Err(error) => {
                    refused.push(RenameStep {
                        from: input.path.clone(),
                        to: String::new(),
                        problem: Some(error),
                        temporary: false,
                    });
                    continue;
                }
            };
        if expanded.is_empty() {
            refused.push(RenameStep {
                from: input.path.clone(),
                to: String::new(),
                problem: Some("The pattern produced an empty name".to_string()),
                temporary: false,
            });
            continue;
        }
        let mut name = expanded;
        if Path::new(&name).extension().is_none() && !input.extension().is_empty() {
            name.push('.');
            name.push_str(&input.extension());
        }
        if let Some(problem) = name_problem(&name) {
            refused.push(RenameStep {
                from: input.path.clone(),
                to: name,
                problem: Some(problem),
                temporary: false,
            });
            continue;
        }
        let target = Path::new(&input.parent())
            .join(&name)
            .to_string_lossy()
            .to_string();
        if target.eq_ignore_ascii_case(&input.path) {
            plan.unchanged += 1;
            continue;
        }
        pairs.push((input.path.clone(), target));
    }

    // Two files may not end up with the same name, and a target that exists
    // outside this selection is a conflict.
    let sources: HashSet<String> = pairs
        .iter()
        .map(|(from, _)| from.to_lowercase())
        .collect();
    let mut claimed: HashSet<String> = HashSet::new();
    let mut movable: Vec<(String, String)> = Vec::new();
    for (from, to) in pairs {
        let key = to.to_lowercase();
        let problem = if claimed.contains(&key) {
            Some("Another file in this batch targets it".to_string())
        } else if Path::new(&to).exists() && !sources.contains(&key) {
            Some("A file with that name already exists".to_string())
        } else {
            None
        };
        match problem {
            Some(problem) => refused.push(RenameStep {
                from,
                to,
                problem: Some(problem),
                temporary: false,
            }),
            None => {
                claimed.insert(key);
                movable.push((from, to));
            }
        }
    }

    for (from, to, temporary) in order_moves(&movable) {
        plan.steps.push(RenameStep {
            from,
            to,
            problem: None,
            temporary,
        });
        if !temporary {
            plan.ready += 1;
        }
    }
    plan.refused += refused.len();
    plan.steps.extend(refused);
    plan
}

/// Order `from -> to` moves so no step lands on a file that has not moved
/// yet. Cycles are parked on a temporary name. Returns `(from, to, temp)`.
pub fn order_moves(pairs: &[(String, String)]) -> Vec<(String, String, bool)> {
    let mut sources: Vec<String> = pairs.iter().map(|(from, _)| from.clone()).collect();
    let targets: Vec<String> = pairs.iter().map(|(_, to)| to.clone()).collect();
    let mut done = vec![false; pairs.len()];
    let mut ordered = Vec::new();
    let mut temporary = 0usize;
    let mut remaining: Vec<usize> = (0..pairs.len()).collect();
    while !remaining.is_empty() {
        let mut progressed = false;
        let mut still = Vec::new();
        for index in remaining {
            let target = targets[index].to_lowercase();
            let blocked = (0..pairs.len()).any(|other| {
                other != index
                    && !done[other]
                    && sources[other].to_lowercase() == target
            });
            if blocked {
                still.push(index);
                continue;
            }
            ordered.push((sources[index].clone(), targets[index].clone(), false));
            done[index] = true;
            progressed = true;
        }
        if !progressed {
            // A cycle: park one file so the rest can move into place.
            let index = still[0];
            let parked = temporary_name(&sources[index], temporary);
            temporary += 1;
            ordered.push((sources[index].clone(), parked.clone(), true));
            sources[index] = parked;
        }
        remaining = still;
    }
    ordered
}

fn temporary_name(source: &str, number: usize) -> String {
    let path = Path::new(source);
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    for attempt in 0..1000 {
        let candidate = parent.join(format!(
            ".dfe-rename-{number}-{attempt}-{name}.tmp"
        ));
        if !candidate.exists() {
            return candidate.to_string_lossy().to_string();
        }
    }
    parent
        .join(format!(".dfe-rename-{number}-{name}.tmp"))
        .to_string_lossy()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(path: &str) -> RenameInput {
        RenameInput::new(path, false)
    }

    #[test]
    fn patterns_fill_tokens() {
        let mut item = input(r"C:\Work\holiday.JPG");
        item.modified_ms = Some(1_709_596_800_000);
        assert_eq!(
            expand_rename_template("{name}-{n}-{date}.{ext}", &item, 3, 2).unwrap(),
            "holiday-03-2024-03-05.jpg"
        );
        assert_eq!(
            expand_rename_template("{parent}\\{name}", &item, 1, 0).unwrap(),
            "Work\\holiday"
        );
        assert!(expand_rename_template("{nmae}", &item, 1, 0).is_err());
    }

    #[test]
    fn a_plain_pattern_renames_in_order() {
        let inputs = [input(r"C:\a\one.txt"), input(r"C:\a\two.txt")];
        let options = RenameOptions {
            pattern: "file-{n}".to_string(),
            padding: 2,
            ..Default::default()
        };
        let plan = build_rename_plan(&inputs, &options);
        assert_eq!(plan.ready, 2);
        assert_eq!(plan.refused, 0);
        let pairs = plan.final_pairs();
        assert_eq!(pairs[0].1, r"C:\a\file-01.txt");
        assert_eq!(pairs[1].1, r"C:\a\file-02.txt");
    }

    #[test]
    fn order_moves_resolves_a_swap() {
        let pairs = vec![
            (r"C:\a\a.txt".to_string(), r"C:\a\b.txt".to_string()),
            (r"C:\a\b.txt".to_string(), r"C:\a\a.txt".to_string()),
        ];
        let ordered = order_moves(&pairs);
        assert_eq!(ordered.len(), 3, "{ordered:?}");
        assert!(ordered[0].2, "the first hop is temporary");
        assert_eq!(ordered[1], (r"C:\a\b.txt".to_string(), r"C:\a\a.txt".to_string(), false));
        assert_eq!(ordered[2].1, r"C:\a\b.txt");
    }

    #[test]
    fn duplicate_targets_are_refused() {
        let inputs = [input(r"C:\a\one.txt"), input(r"C:\a\two.txt")];
        let options = RenameOptions {
            pattern: "same".to_string(),
            ..Default::default()
        };
        let plan = build_rename_plan(&inputs, &options);
        assert_eq!(plan.ready, 1);
        assert_eq!(plan.refused, 1);
    }

    #[test]
    fn unchanged_names_are_not_steps() {
        let inputs = [input(r"C:\a\one.txt")];
        let plan = build_rename_plan(&inputs, &RenameOptions::default());
        assert_eq!(plan.unchanged, 1);
        assert!(plan.steps.is_empty());
    }

    #[test]
    fn bad_names_are_refused() {
        let inputs = [input(r"C:\a\one.txt")];
        let options = RenameOptions {
            pattern: "what?".to_string(),
            ..Default::default()
        };
        let plan = build_rename_plan(&inputs, &options);
        assert_eq!(plan.ready, 0);
        assert_eq!(plan.refused, 1);
        assert!(plan.steps[0].problem.is_some());
    }
}
