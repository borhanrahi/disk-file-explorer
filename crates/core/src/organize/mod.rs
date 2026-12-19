//! Rules-based file organizer: conditions, actions, safety checks and a
//! dry-run plan. Nothing here touches the disk, so a plan can be shown,
//! validated and tested before anything moves.

pub mod plan;
pub mod rule;
pub mod safety;
pub mod summary;

pub use plan::{OrganizeInput, OrganizePlan, PlanAction, PlanStep, build_plan};
pub use rule::{
    FileFacts, FileKind, OrganizerRule, RuleAction, RuleConditions, expand_template, next_rule_id,
};
pub use safety::target_problem;
pub use summary::PlanSummary;
