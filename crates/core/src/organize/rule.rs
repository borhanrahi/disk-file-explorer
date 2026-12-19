//! One organizer rule: what a file must look like to match, and what happens
//! to it when it does.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// Broad family of a file, decided from its extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FileKind {
    Image,
    Video,
    Audio,
    Document,
    Archive,
    Program,
    #[default]
    Other,
}

impl FileKind {
    pub const ALL: [FileKind; 7] = [
        FileKind::Image,
        FileKind::Video,
        FileKind::Audio,
        FileKind::Document,
        FileKind::Archive,
        FileKind::Program,
        FileKind::Other,
    ];

    pub fn key(self) -> &'static str {
        match self {
            FileKind::Image => "image",
            FileKind::Video => "video",
            FileKind::Audio => "audio",
            FileKind::Document => "document",
            FileKind::Archive => "archive",
            FileKind::Program => "program",
            FileKind::Other => "other",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            FileKind::Image => "Image",
            FileKind::Video => "Video",
            FileKind::Audio => "Audio",
            FileKind::Document => "Document",
            FileKind::Archive => "Archive",
            FileKind::Program => "Program",
            FileKind::Other => "Other",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "image" => FileKind::Image,
            "video" => FileKind::Video,
            "audio" => FileKind::Audio,
            "document" => FileKind::Document,
            "archive" => FileKind::Archive,
            "program" => FileKind::Program,
            "other" => FileKind::Other,
            _ => return None,
        })
    }

    /// The family an extension belongs to (lowercase, without the dot).
    pub fn of_extension(extension: &str) -> Self {
        match extension.trim_start_matches('.').to_lowercase().as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "avif" | "tif" | "tiff"
            | "svg" | "heic" | "raw" | "cr2" | "nef" | "dng" => FileKind::Image,
            "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" | "m4v" | "flv" | "mpeg" | "mpg" => {
                FileKind::Video
            }
            "mp3" | "wav" | "flac" | "ogg" | "opus" | "aac" | "m4a" | "aiff" | "aif" | "wma" => {
                FileKind::Audio
            }
            "pdf" | "doc" | "docx" | "txt" | "md" | "markdown" | "rtf" | "odt" | "html" | "htm"
            | "epub" | "json" | "csv" | "tsv" | "xlsx" | "ods" => FileKind::Document,
            "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "iso" | "zst" => {
                FileKind::Archive
            }
            "exe" | "dll" | "msi" | "bat" | "cmd" | "ps1" | "lnk" | "app" => FileKind::Program,
            _ => FileKind::Other,
        }
    }
}

/// What the planner knows about one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFacts {
    pub name: String,
    pub stem: String,
    pub extension: String,
    pub kind: FileKind,
    pub size: u64,
    pub modified_ms: Option<u64>,
}

impl FileFacts {
    pub fn from_path(path: &Path, size: u64, modified_ms: Option<u64>) -> Self {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        let stem = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_else(|| name.clone());
        let extension = path
            .extension()
            .map(|extension| extension.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        Self {
            kind: FileKind::of_extension(&extension),
            name,
            stem,
            extension,
            size,
            modified_ms,
        }
    }
}

/// Conditions are ANDed; an empty condition is ignored.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RuleConditions {
    /// Case-insensitive substring of the file name.
    pub name_contains: String,
    /// Comma or space separated extensions, with or without the dot.
    pub extensions: String,
    pub kind: Option<FileKind>,
    pub min_size_mb: Option<u64>,
    pub max_size_mb: Option<u64>,
    /// Only files modified at least this many days ago.
    pub older_days: Option<u64>,
    /// Only files modified within this many days.
    pub newer_days: Option<u64>,
}

impl RuleConditions {
    pub fn is_empty(&self) -> bool {
        self.name_contains.trim().is_empty()
            && self.extension_list().is_empty()
            && self.kind.is_none()
            && self.min_size_mb.is_none()
            && self.max_size_mb.is_none()
            && self.older_days.is_none()
            && self.newer_days.is_none()
    }

    /// The extension condition as normalized lowercase names.
    pub fn extension_list(&self) -> Vec<String> {
        self.extensions
            .split(|character: char| {
                character == ',' || character == ';' || character.is_whitespace()
            })
            .map(|part| part.trim().trim_start_matches('.').to_lowercase())
            .filter(|part| !part.is_empty())
            .collect()
    }

    pub fn matches(&self, file: &FileFacts, now_ms: u64) -> bool {
        if !self.name_contains.trim().is_empty() {
            let needle = self.name_contains.trim().to_lowercase();
            if !file.name.to_lowercase().contains(&needle) {
                return false;
            }
        }
        let extensions = self.extension_list();
        if !extensions.is_empty() && !extensions.iter().any(|ext| *ext == file.extension) {
            return false;
        }
        if let Some(kind) = self.kind
            && kind != file.kind
        {
            return false;
        }
        if let Some(min) = self.min_size_mb
            && file.size < min.saturating_mul(1024 * 1024)
        {
            return false;
        }
        if let Some(max) = self.max_size_mb
            && file.size > max.saturating_mul(1024 * 1024)
        {
            return false;
        }
        if self.older_days.is_some() || self.newer_days.is_some() {
            let Some(modified) = file.modified_ms else {
                return false;
            };
            let day = 24 * 60 * 60 * 1000u64;
            if let Some(days) = self.older_days
                && modified > now_ms.saturating_sub(days.saturating_mul(day))
            {
                return false;
            }
            if let Some(days) = self.newer_days
                && modified < now_ms.saturating_sub(days.saturating_mul(day))
            {
                return false;
            }
        }
        true
    }
}

/// What a matching rule does. Only Recycle Bin deletion exists here: the
/// organizer never deletes permanently.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type", content = "value")]
pub enum RuleAction {
    /// Move into this folder (absolute, or relative to the organized folder).
    MoveTo(String),
    /// Move into a folder built from the template, below the organized folder.
    MoveToTemplate(String),
    /// Rename in place with the template.
    RenameTemplate(String),
    /// Send the file to the Recycle Bin.
    Recycle,
}

impl RuleAction {
    pub fn key(&self) -> &'static str {
        match self {
            RuleAction::MoveTo(_) => "moveTo",
            RuleAction::MoveToTemplate(_) => "moveToTemplate",
            RuleAction::RenameTemplate(_) => "renameTemplate",
            RuleAction::Recycle => "recycle",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            RuleAction::MoveTo(_) => "Move to folder",
            RuleAction::MoveToTemplate(_) => "Move by template",
            RuleAction::RenameTemplate(_) => "Rename",
            RuleAction::Recycle => "Recycle Bin",
        }
    }

    /// The folder or name template, when the action has one.
    pub fn template(&self) -> &str {
        match self {
            RuleAction::MoveTo(value)
            | RuleAction::MoveToTemplate(value)
            | RuleAction::RenameTemplate(value) => value,
            RuleAction::Recycle => "",
        }
    }

    pub fn set_template(&mut self, text: String) {
        match self {
            RuleAction::MoveTo(value)
            | RuleAction::MoveToTemplate(value)
            | RuleAction::RenameTemplate(value) => *value = text,
            RuleAction::Recycle => {}
        }
    }
}

/// One rule in the organizer list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OrganizerRule {
    pub id: u64,
    pub name: String,
    pub enabled: bool,
    pub conditions: RuleConditions,
    pub action: RuleAction,
}

impl Default for OrganizerRule {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            enabled: true,
            conditions: RuleConditions::default(),
            action: RuleAction::MoveToTemplate("{kind}".to_string()),
        }
    }
}

impl OrganizerRule {
    pub fn with_id(mut self, id: u64) -> Self {
        self.id = id;
        self
    }

    /// The label shown in the rule list and in plan steps.
    pub fn display_name(&self, index: usize) -> String {
        if self.name.trim().is_empty() {
            format!("Rule {}", index + 1)
        } else {
            self.name.trim().to_string()
        }
    }

    pub fn matches(&self, file: &FileFacts, now_ms: u64) -> bool {
        self.enabled && self.conditions.matches(file, now_ms)
    }
}

/// The next unused rule id.
pub fn next_rule_id(rules: &[OrganizerRule]) -> u64 {
    rules.iter().map(|rule| rule.id).max().unwrap_or(0) + 1
}

/// Fill `{name}`, `{ext}`, `{kind}`, `{year}`, `{month}` and `{day}`.
/// `{{` and `}}` are literal braces. Unknown variables are an error so a typo
/// never silently produces an odd folder name.
pub fn expand_template(
    template: &str,
    file: &FileFacts,
    modified_ms: Option<u64>,
) -> Result<String, String> {
    let (year, month, day) = match modified_ms {
        Some(ms) => {
            let (year, month, day) = ymd_from_ms(ms);
            (year.to_string(), format!("{month:02}"), format!("{day:02}"))
        }
        None => (String::new(), String::new(), String::new()),
    };
    let mut out = String::with_capacity(template.len() + 16);
    let mut chars = template.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                out.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                out.push('}');
            }
            '{' => {
                let mut variable = String::new();
                let mut closed = false;
                for next in chars.by_ref() {
                    if next == '}' {
                        closed = true;
                        break;
                    }
                    variable.push(next);
                }
                if !closed {
                    return Err("Unclosed { in the template".to_string());
                }
                let value = match variable.trim().to_lowercase().as_str() {
                    "name" => file.stem.clone(),
                    "ext" => file.extension.clone(),
                    "kind" => file.kind.key().to_string(),
                    "year" => year.clone(),
                    "month" => month.clone(),
                    "day" => day.clone(),
                    other => {
                        return Err(format!("Unknown template variable {{{other}}}"));
                    }
                };
                out.push_str(&value);
            }
            other => out.push(other),
        }
    }
    Ok(out.trim().to_string())
}

/// UTC year, month and day from milliseconds since the Unix epoch.
pub fn ymd_from_ms(ms: u64) -> (u64, u64, u64) {
    let days = ms / (24 * 60 * 60 * 1000);
    let (year, month, day) = civil_from_days(days as i64);
    (year as u64, month as u64, day as u64)
}

/// Howard Hinnant's days-to-civil algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((if m <= 2 { y + 1 } else { y }), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(name: &str, size: u64, modified_ms: Option<u64>) -> FileFacts {
        FileFacts::from_path(Path::new(name), size, modified_ms)
    }

    #[test]
    fn kind_comes_from_the_extension() {
        assert_eq!(FileKind::of_extension("JPG"), FileKind::Image);
        assert_eq!(FileKind::of_extension("mp4"), FileKind::Video);
        assert_eq!(FileKind::of_extension("zip"), FileKind::Archive);
        assert_eq!(FileKind::of_extension("xyz"), FileKind::Other);
    }

    #[test]
    fn empty_conditions_match_everything() {
        let conditions = RuleConditions::default();
        assert!(conditions.is_empty());
        assert!(conditions.matches(&facts("a.txt", 4, Some(10)), 100));
    }

    #[test]
    fn conditions_are_anded() {
        let conditions = RuleConditions {
            name_contains: "report".to_string(),
            extensions: ".PDF, docx".to_string(),
            kind: Some(FileKind::Document),
            min_size_mb: Some(1),
            ..Default::default()
        };
        assert!(conditions.matches(&facts("Q3 report.pdf", 2 * 1024 * 1024, None), 0));
        assert!(!conditions.matches(&facts("Q3 report.pdf", 10, None), 0));
        assert!(!conditions.matches(&facts("Q3 summary.pdf", 2 * 1024 * 1024, None), 0));
        assert!(!conditions.matches(&facts("Q3 report.png", 2 * 1024 * 1024, None), 0));
    }

    #[test]
    fn age_conditions_need_a_modified_time() {
        let day = 24 * 60 * 60 * 1000;
        let conditions = RuleConditions {
            older_days: Some(30),
            ..Default::default()
        };
        let now = 100 * day;
        assert!(conditions.matches(&facts("old.txt", 1, Some(now - 31 * day)), now));
        assert!(!conditions.matches(&facts("new.txt", 1, Some(now - 10 * day)), now));
        assert!(!conditions.matches(&facts("unknown.txt", 1, None), now));
    }

    #[test]
    fn templates_expand_known_variables() {
        // 2024-03-05 UTC
        let modified = 1_709_596_800_000u64;
        let file = facts("Holiday.JPG", 1, Some(modified));
        assert_eq!(
            expand_template(
                "{kind}\\{year}-{month}\\{name}.{ext}",
                &file,
                Some(modified)
            )
            .unwrap(),
            "image\\2024-03\\Holiday.jpg"
        );
        assert_eq!(
            expand_template("{{literal}}", &file, None).unwrap(),
            "{literal}"
        );
    }

    #[test]
    fn templates_reject_unknown_variables() {
        let file = facts("a.txt", 1, None);
        assert!(expand_template("{nmae}", &file, None).is_err());
        assert!(expand_template("{name", &file, None).is_err());
    }
}
