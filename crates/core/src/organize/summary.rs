//! Counts for a dry-run plan, shown above the preview list.

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanSummary {
    /// Files matched by a rule.
    pub matched: usize,
    /// Steps that can run: no conflict, no invalid target.
    pub ready: usize,
    pub moves: usize,
    pub renames: usize,
    pub recycled: usize,
    /// Steps refused because the target exists or is invalid.
    pub conflicts: usize,
    /// Bytes handled by the ready steps.
    pub bytes: u64,
    /// Files no rule matched.
    pub unmatched: usize,
}

impl PlanSummary {
    pub fn headline(&self) -> String {
        if self.matched == 0 {
            return "No files match the rules".to_string();
        }
        let mut parts = Vec::new();
        if self.moves > 0 {
            parts.push(format!(
                "{} move{}",
                self.moves,
                if self.moves == 1 { "" } else { "s" }
            ));
        }
        if self.renames > 0 {
            parts.push(format!(
                "{} rename{}",
                self.renames,
                if self.renames == 1 { "" } else { "s" }
            ));
        }
        if self.recycled > 0 {
            parts.push(format!("{} to the Recycle Bin", self.recycled));
        }
        let actions = if parts.is_empty() {
            "nothing to do".to_string()
        } else {
            parts.join(", ")
        };
        let mut headline = format!(
            "{} of {} matched file{} ready: {actions}",
            self.ready,
            self.matched,
            if self.matched == 1 { "" } else { "s" }
        );
        if self.conflicts > 0 {
            headline.push_str(&format!(" - {} refused", plural(self.conflicts)));
        }
        headline
    }
}

fn plural(count: usize) -> String {
    if count == 1 {
        "1".to_string()
    } else {
        format!("{count}")
    }
}
