//! Workspace state that outlives one window: per-folder layouts, colour tags,
//! the Shelf, saved tab sessions and remote bookmarks.
//!
//! Everything lives in one readable JSON file under the app data folder. A
//! missing or damaged file is treated as an empty workspace, never an error the
//! UI has to handle.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::low_disk::{DEFAULT_LOW_DISK_PERCENT, normalize_low_disk_percent};

/// How one folder was laid out last time. Strings keep the file readable and
/// let the UI add a view without breaking an older file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FolderLayout {
    pub view: Option<String>,
    pub sort_key: Option<String>,
    pub sort_dir: Option<i8>,
    pub group_by: Option<String>,
    pub show_hidden: Option<bool>,
    /// Details-view metadata columns, by key.
    pub columns: Option<Vec<String>>,
}

/// One tab inside a saved session.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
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
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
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
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteBookmark {
    /// `ftp://[user@]host[:port]` or `sftp://[user@]host[:port]`.
    pub url: String,
    pub label: String,
}

/// Media Engine options, edited in the player's own settings panel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlayerSettings {
    /// Mouse wheel notch seek step in seconds (up rewinds, down forwards).
    pub wheel_seek_seconds: f64,
    pub volume: f32,
    pub muted: bool,
    pub subtitles: bool,
    /// Subtitle text size in logical pixels.
    pub subtitle_size: u32,
    pub subtitle_delay_ms: i32,
    pub loop_file: bool,
    pub autoplay: bool,
    /// Keep the picture-in-picture window above other windows.
    pub pip_on_top: bool,
    pub remember_position: bool,
    pub show_waveform: bool,
    pub show_playlist: bool,
    /// HDR output: "auto" (HDR when the display supports it), "tonemap"
    /// (always tone map to SDR) or "passthrough" (send HDR straight, clip on SDR).
    pub hdr_mode: String,
    /// Tone mapping curve: "bt.2390", "hable" or "clip".
    pub tone_mapping: String,
}

impl Default for PlayerSettings {
    fn default() -> Self {
        PlayerSettings {
            wheel_seek_seconds: 5.0,
            volume: 1.0,
            muted: false,
            subtitles: true,
            subtitle_size: 20,
            subtitle_delay_ms: 0,
            loop_file: false,
            autoplay: true,
            pip_on_top: true,
            remember_position: true,
            show_waveform: true,
            show_playlist: true,
            hdr_mode: "auto".to_string(),
            tone_mapping: "bt.2390".to_string(),
        }
    }
}

impl PlayerSettings {
    /// The wheel step clamped to a usable range.
    pub fn wheel_step(&self) -> f64 {
        if self.wheel_seek_seconds.is_finite() {
            self.wheel_seek_seconds.clamp(0.5, 120.0)
        } else {
            5.0
        }
    }
}

fn default_low_disk_percent() -> u8 {
    DEFAULT_LOW_DISK_PERCENT
}

fn deserialize_low_disk_percent<'de, D>(deserializer: D) -> Result<u8, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer).unwrap_or(serde_json::Value::Null);
    let parsed = value
        .as_u64()
        .and_then(|number| u8::try_from(number).ok())
        .unwrap_or(DEFAULT_LOW_DISK_PERCENT);
    Ok(normalize_low_disk_percent(parsed))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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
    /// Media Engine settings.
    pub player: PlayerSettings,
    /// Per-extension open choice: `kestrel` (built-in player) or `system`
    /// (Windows default). Missing means the built-in player for audio/video.
    pub open_with: BTreeMap<String, String>,
    /// Dock the side preview under the file list instead of beside it.
    pub preview_bottom: bool,
    /// Recently played files, newest first.
    pub recent_media: Vec<String>,
    /// Resume positions in seconds, keyed by the lowercased path.
    pub media_positions: BTreeMap<String, f64>,
    /// Unix seconds of the last update check; 0 means it never ran.
    pub update_checked_at: u64,
    /// A release version the user chose to skip.
    pub update_skipped: String,
    /// Low disk warning threshold: 0 (off) or 5, 10, 15 percent.
    #[serde(
        default = "default_low_disk_percent",
        deserialize_with = "deserialize_low_disk_percent"
    )]
    pub low_disk_warning: u8,
    /// Appearance: "light" or "dark".
    pub theme_mode: String,
    /// Accent name from `theme::ACCENTS` (empty means Periwinkle).
    pub accent: String,
    /// Interface language id (empty means English).
    pub language: String,
    /// Size format: "binary" (default), "iec" or "decimal".
    pub size_units: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            layouts: BTreeMap::new(),
            tags: BTreeMap::new(),
            shelf: Vec::new(),
            sessions: BTreeMap::new(),
            session: None,
            remotes: Vec::new(),
            nearby_enabled: false,
            nearby_auto_accept: false,
            nearby_name: String::new(),
            organizer_rules: Vec::new(),
            search_recents: Vec::new(),
            search_picks: BTreeMap::new(),
            player: PlayerSettings::default(),
            open_with: BTreeMap::new(),
            preview_bottom: false,
            recent_media: Vec::new(),
            media_positions: BTreeMap::new(),
            update_checked_at: 0,
            update_skipped: String::new(),
            low_disk_warning: DEFAULT_LOW_DISK_PERCENT,
            theme_mode: String::new(),
            accent: String::new(),
            language: String::new(),
            size_units: String::new(),
        }
    }
}

impl Settings {
    /// The effective low-disk warning share, normalized to 0, 5, 10 or 15.
    pub fn low_disk_percent(&self) -> u8 {
        normalize_low_disk_percent(self.low_disk_warning)
    }

    /// Set the low-disk warning share; anything not offered becomes the default.
    pub fn set_low_disk_warning(&mut self, value: u8) {
        self.low_disk_warning = normalize_low_disk_percent(value);
    }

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

    /// True when the built-in Media Engine should open this extension by
    /// default (audio/video unless the user chose otherwise).
    pub fn uses_builtin_media_player(&self, extension: &str) -> bool {
        let ext = extension.trim_start_matches('.').to_ascii_lowercase();
        match self.open_with.get(&ext).map(String::as_str) {
            Some("system") => false,
            Some("kestrel") => true,
            Some(_) => false,
            None => crate::media::is_media_extension(&ext),
        }
    }

    /// The stored open choice for an extension (`kestrel`, `system` or a
    /// program path), when the user picked one.
    pub fn open_with_choice(&self, extension: &str) -> Option<&str> {
        let ext = extension.trim_start_matches('.').to_ascii_lowercase();
        self.open_with.get(&ext).map(String::as_str)
    }

    /// Set (or clear with `None`) the open choice for one extension.
    pub fn set_open_with(&mut self, extension: &str, choice: Option<&str>) {
        let ext = extension.trim_start_matches('.').to_ascii_lowercase();
        if ext.is_empty() {
            return;
        }
        match choice {
            Some(value) if !value.is_empty() => {
                self.open_with.insert(ext, value.to_string());
            }
            _ => {
                self.open_with.remove(&ext);
            }
        }
    }

    /// Remember a played file at the front of the recent list.
    pub fn remember_media(&mut self, path: &str) {
        let key = layout_key(path);
        self.recent_media.retain(|item| layout_key(item) != key);
        self.recent_media.insert(0, path.to_string());
        self.recent_media.truncate(30);
    }

    pub fn media_position(&self, path: &str) -> Option<f64> {
        self.media_positions.get(&layout_key(path)).copied()
    }

    pub fn set_media_position(&mut self, path: &str, seconds: Option<f64>) {
        let key = layout_key(path);
        match seconds {
            Some(value) if value.is_finite() && value > 0.5 => {
                self.media_positions.insert(key, value);
            }
            _ => {
                self.media_positions.remove(&key);
            }
        }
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
    let mut normalized = settings.clone();
    normalized.low_disk_warning = normalize_low_disk_percent(normalized.low_disk_warning);
    let text = serde_json::to_string_pretty(&normalized)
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
                columns: Some(vec!["modified".into(), "size".into()]),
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
    fn player_defaults_and_open_with_choices() {
        let mut settings = Settings::default();
        assert_eq!(settings.player.wheel_seek_seconds, 5.0);
        assert_eq!(settings.player.wheel_step(), 5.0);
        assert!(settings.uses_builtin_media_player("MP4"));
        assert!(settings.uses_builtin_media_player("mp3"));
        assert!(!settings.uses_builtin_media_player("txt"));
        settings.set_open_with("mp4", Some("system"));
        assert!(!settings.uses_builtin_media_player("mp4"));
        settings.set_open_with(".MP4", None);
        assert!(settings.uses_builtin_media_player("mp4"));
        settings.player.wheel_seek_seconds = 0.0;
        assert_eq!(settings.player.wheel_step(), 0.5);
    }

    #[test]
    fn media_recents_positions_and_player_round_trip() {
        let path = temp_file("media");
        let mut settings = Settings::default();
        settings.remember_media("E:\\Work\\a.mp4");
        settings.remember_media("E:\\Work\\b.mp3");
        settings.remember_media("e:/work/A.MP4");
        assert_eq!(
            settings.recent_media,
            vec!["e:/work/A.MP4".to_string(), "E:\\Work\\b.mp3".to_string()]
        );
        settings.set_media_position("E:\\Work\\a.mp4", Some(42.5));
        settings.set_open_with("mkv", Some("system"));
        settings.player.wheel_seek_seconds = 10.0;
        settings.player.subtitles = false;
        settings.preview_bottom = true;
        save_to(&path, &settings).unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded, settings);
        assert_eq!(loaded.media_position("e:/work/A.MP4"), Some(42.5));
        assert_eq!(loaded.player.wheel_seek_seconds, 10.0);
        assert!(!loaded.uses_builtin_media_player("mkv"));
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn a_missing_file_is_an_empty_workspace() {
        let path = temp_file("missing");
        std::fs::remove_file(&path).ok();
        assert_eq!(load_from(&path), Settings::default());
    }

    #[test]
    fn low_disk_warning_defaults_to_ten_and_keeps_offered_choices() {
        let path = temp_file("lowdisk");
        assert_eq!(Settings::default().low_disk_warning, 10);
        for value in [0, 5, 10, 15] {
            let mut settings = Settings::default();
            settings.set_low_disk_warning(value);
            save_to(&path, &settings).unwrap();
            assert_eq!(load_from(&path).low_disk_warning, value);
        }
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn invalid_low_disk_values_become_the_default_never_off() {
        let path = temp_file("lowdisk-invalid");
        for raw in ["7", "100", "\"10\"", "\"off\"", "null", "-3", "true"] {
            std::fs::write(
                &path,
                format!(r#"{{"lowDiskWarning":{raw},"theme":"dark"}}"#),
            )
            .unwrap();
            let loaded = load_from(&path);
            assert_eq!(loaded.low_disk_warning, 10, "raw value {raw}");
        }
        // A settings file from before the warning existed gets the default.
        std::fs::write(&path, r#"{"previewBottom":true}"#).unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded.low_disk_warning, 10);
        assert!(loaded.preview_bottom);
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn invalid_low_disk_value_is_saved_as_the_default() {
        let path = temp_file("lowdisk-save");
        let mut settings = Settings::default();
        settings.low_disk_warning = 7;
        save_to(&path, &settings).unwrap();
        assert_eq!(load_from(&path).low_disk_warning, 10);
        std::fs::remove_file(path).ok();
    }
}
