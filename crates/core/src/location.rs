use serde::{Deserialize, Serialize};

/// A well-known folder shown in the sidebar / command palette.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    pub id: String,
    pub label: String,
    pub path: String,
    /// Free-form grouping hint for the UI (`user`, `media`, ...).
    pub kind: String,
}
