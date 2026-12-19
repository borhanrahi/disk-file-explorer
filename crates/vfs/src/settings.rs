//! Workspace state that outlives one window: per-folder layouts, colour tags,
//! the Shelf, saved tab sessions and remote bookmarks.
//!
//! Everything lives in one readable JSON file under the app data folder. A
//! missing or damaged file is treated as an empty workspace, never an error the
//! UI has to handle.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How one folder was laid out last time. Strings keep the file readable and
/// let the UI add a view without breaking an older file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FolderLayout {
    pub view: Option<String>,
    pub sort_key: Option<String>,
    pub sort_dir: Option<i8>,
    pub group_by: Option<String>,
    pub show_hidden: Option<bool>,
}

/// One tab inside a saved session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SavedTab {
    pub history: Vec<String>,
    pub index: usize,
    pub name: Option<String>,
    pub pinned: bool,
    /// The page the tab showed (Explorer, Uninstaller, ...).
    pub page: Option<String>,
}

impl SavedTab {
    pub fn current_path(&self) -> &str {
        self.history
            .get(self.index)
            .map(String::as_str)
            .unwrap_or("C:\\")
    }
}

/// A set of open tabs, either the live session restored at launch or a named
/// one the user saved.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SavedSession {
    pub tabs: Vec<SavedTab>,
    pub active: usize,
    pub secondary: Vec<SavedTab>,
    pub secondary_active: usize,
    /// Unix seconds, 0 while it is the live session.
    pub saved_at: u64,
}

impl SavedSession {
    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty() && self.secondary.is_empty()
    }
}

/// A remote server the user connected to, without its password.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteBookmark {
    /// `ftp://[user@]host[:port]` or `sftp://[user@]host[:port]`.
    pub url: String,
    pub label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub layouts: BTreeMap<String, FolderLayout>,
    pub tags: BTreeMap<String, String>,
    pub shelf: Vec<String>,
    pub sessions: BTreeMap<String, SavedSession>,
    /// The session restored on the next launch.
    pub session: Option<SavedSession>,
    pub remotes: Vec<RemoteBookmark>,
    /// Nearby Send: off until the user turns it on.
    pub nearby_enabled: bool,
    /// Files from paired devices are taken into the inbox without asking.
    pub nearby_auto_accept: bool,
    /// The name other devices show (empty uses the computer name).
    pub nearby_name: String,
    /// The organizer's saved rules, edited in the Organizer panel.
    pub organizer_rules: Vec<dfe_core::organize::OrganizerRule>,
    /// Quick search: opened targets, newest first, for recency ranking.
    pub search_recents: Vec<String>,
    /// Quick search: how often each target was opened.
    pub search_picks: BTreeMap<String, u64>,
}

impl Settings {
    /// A folder's saved layout, when it has one.
    pub fn layout_for(&self, path: &str) -> Option<&FolderLayout> {
        self.layouts.get(&layout_key(path))
    }

    pub fn set_layout(&mut self, path: &str, layout: FolderLayout) {
        self.layouts.insert(layout_key(path), layout);
    }

    /// The colour tag of a path: red, orange, yellow, green, blue, purple, grey.
    pub fn tag_for(&self, path: &str) -> Option<&str> {
        self.tags.get(&layout_key(path)).map(String::as_str)
    }

    pub fn set_tag(&mut self, path: &str, tag: Option<&str>) {
        let key = layout_key(path);
        match tag {
            Some(tag) if !tag.is_empty() => {
                self.tags.insert(key, tag.to_string());
            }
            _ => {
                self.tags.remove(&key);
            }
        }
    }

    /// Put a path on the Shelf; returns false when it was already there.
    pub fn shelf_add(&mut self, path: &str) -> bool {
        let key = layout_key(path);
        if self.shelf.iter().any(|item| layout_key(item) == key) {
            return false;
        }
        self.shelf.push(path.to_string());
        true
    }

    pub fn shelf_remove(&mut self, path: &str) {
        let key = layout_key(path);
        self.shelf.retain(|item| layout_key(item) != key);
    }

    pub fn shelf_clear(&mut self) {
        self.shelf.clear();
    }

    /// Remember the open tabs so the next launch lands where this one left.
    pub fn remember_session(&mut self, session: SavedSession) {
        self.session = Some(session);
    }

    pub fn save_session_as(&mut self, name: &str, mut session: SavedSession) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        session.saved_at = unix_seconds();
        self.sessions.insert(name.to_string(), session);
    }

    pub fn delete_session(&mut self, name: &str) {
        self.sessions.remove(name);
    }

    /// Remember a remote server the user connected to, updating its label when
    /// the same address is already known.
    pub fn bookmark_remote(&mut self, url: &str, label: &str) {
        let base = remote_base(url);
        if base.is_empty() {
            return;
        }
        match self.remotes.iter_mut().find(|item| item.url == base) {
            Some(existing) => existing.label = label.to_string(),
            None => self.remotes.push(RemoteBookmark {
                url: base,
                label: label.to_string(),
            }),
        }
        self.remotes.sort_by(|a, b| a.label.cmp(&b.label));
    }

    pub fn forget_remote(&mut self, url: &str) {
        self.remotes.retain(|item| item.url != url);
    }
}

/// `scheme://[user@]host[:port]` without the path, for bookmarking.
pub fn remote_base(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return String::new();
    };
    let authority = rest.split('/').next().unwrap_or(rest);
    if authority.is_empty() {
        String::new()
    } else {
        format!("{scheme}://{authority}")
    }
}

/// Case-insensitive, separator-insensitive key for a path, so `C:\Work` and
/// `c:\work\` share one layout and one tag.
pub fn layout_key(path: &str) -> String {
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

pub fn settings_path() -> Option<PathBuf> {
    crate::data_dir().map(|dir| dir.join("settings.json"))
}

/// Load the workspace; a missing or damaged file gives an empty one.
pub fn load() -> Settings {
    settings_path()
        .map(|path| load_from(&path))
        .unwrap_or_default()
}

pub fn load_from(path: &Path) -> Settings {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Write the workspace atomically, through a sibling temp file.
pub fn save(settings: &Settings) {
    if let Some(path) = settings_path() {
        let _ = save_to(&path, settings);
    }
}

pub fn save_to(path: &Path, settings: &Settings) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(settings)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, text)?;
    std::fs::rename(&temp, path)
}

fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("dfe-settings-{name}-{}.json", std::process::id()))
    }

    #[test]
    fn layout_and_tag_keys_ignore_case_and_trailing_slash() {
        let mut settings = Settings::default();
        settings.set_layout(
            "C:\\Work\\",
            FolderLayout {
                view: Some("photos".into()),
                ..Default::default()
            },
        );
        assert_eq!(
            settings
                .layout_for("c:/work")
                .and_then(|layout| layout.view.as_deref()),
            Some("photos")
        );
        settings.set_tag("C:\\Work\\report.pdf", Some("red"));
        assert_eq!(settings.tag_for("c:\\work\\REPORT.pdf"), Some("red"));
        settings.set_tag("C:\\Work\\report.pdf", None);
        assert_eq!(settings.tag_for("C:\\Work\\report.pdf"), None);
    }

    #[test]
    fn workspace_round_trips_through_the_file() {
        let path = temp_file("roundtrip");
        let mut settings = Settings::default();
        settings.set_layout(
            "E:\\Work",
            FolderLayout {
                view: Some("columns".into()),
                sort_key: Some("size".into()),
                sort_dir: Some(-1),
                group_by: Some("type".into()),
                show_hidden: Some(true),
            },
        );
        settings.shelf_add("E:\\Work\\a.txt");
        assert!(!settings.shelf_add("e:/work/A.TXT"));
        settings.bookmark_remote("sftp://me@host:22/home/me", "me@host");
        settings.save_session_as(
            "work",
            SavedSession {
                tabs: vec![SavedTab {
                    history: vec!["E:\\Work".into()],
                    index: 0,
                    name: Some("work".into()),
                    pinned: true,
                    page: Some("explorer".into()),
                }],
                active: 0,
                ..Default::default()
            },
        );
        save_to(&path, &settings).unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded, settings);
        assert_eq!(
            loaded
                .sessions
                .get("work")
                .and_then(|session| session.tabs.first())
                .and_then(|tab| tab.name.as_deref()),
            Some("work")
        );
        assert_eq!(loaded.remotes[0].url, "sftp://me@host:22");
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn shelf_removes_and_clears() {
        let mut settings = Settings::default();
        settings.shelf_add("a");
        settings.shelf_add("b");
        settings.shelf_remove("A");
        assert_eq!(settings.shelf, vec!["b".to_string()]);
        settings.shelf_clear();
        assert!(settings.shelf.is_empty());
    }

    #[test]
    fn a_missing_file_is_an_empty_workspace() {
        let path = temp_file("missing");
        std::fs::remove_file(&path).ok();
        assert_eq!(load_from(&path), Settings::default());
    }
}
