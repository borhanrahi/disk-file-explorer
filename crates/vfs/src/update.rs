//! Update checks against the project's GitHub releases.
//!
//! The app asks the releases API at most once a week (the timestamp lives in
//! [`crate::settings::Settings`]), compares the newest tag with its own
//! version, and offers to download the Windows setup exe. Nothing here touches
//! the UI: the desktop layer decides when to check and what to show.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The GitHub repository releases are published from.
pub const REPOSITORY: &str = "borhanrahi/rustex";

/// How long to wait between automatic checks: one week.
pub const CHECK_INTERVAL: u64 = 7 * 24 * 60 * 60;

/// One file attached to a release.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReleaseAsset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

/// The newest published release, as the update check needs it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReleaseInfo {
    /// The tag without its leading `v`, e.g. `0.2.0`.
    pub version: String,
    /// The tag exactly as published, e.g. `v0.2.0`.
    pub tag: String,
    /// The release page, for notes and for platforms without an installer.
    pub page_url: String,
    pub assets: Vec<ReleaseAsset>,
}

impl ReleaseInfo {
    /// The Windows setup exe attached to this release, when it has one.
    pub fn installer(&self) -> Option<&ReleaseAsset> {
        self.assets
            .iter()
            .find(|asset| asset.name.starts_with("RustEx-Setup-") && asset.name.ends_with(".exe"))
    }
}

/// Unix seconds now.
pub fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// True when the last check is old enough for a new one.
pub fn check_due(last_check: u64, now: u64) -> bool {
    now.saturating_sub(last_check) >= CHECK_INTERVAL
}

/// `v0.2.0`, `0.2.0` and `0.2.0-beta.1` all give `(0, 2, 0)`.
fn version_parts(text: &str) -> (u64, u64, u64) {
    let text = text.trim().trim_start_matches(['v', 'V']);
    let core = text.split(['-', '+']).next().unwrap_or(text);
    let mut parts = core
        .split('.')
        .map(|part| part.trim().parse::<u64>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

/// True when `latest` is a newer version than `current`.
pub fn is_newer(latest: &str, current: &str) -> bool {
    version_parts(latest) > version_parts(current)
}

/// Read the releases API response. A release without assets is still useful
/// (the page URL can be opened), so only the tag is required.
pub fn parse_release(json: &str) -> Option<ReleaseInfo> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let tag = value.get("tag_name")?.as_str()?.trim().to_string();
    if tag.is_empty() {
        return None;
    }
    let page_url = value
        .get("html_url")
        .and_then(|item| item.as_str())
        .unwrap_or_default()
        .to_string();
    let assets = value
        .get("assets")
        .and_then(|item| item.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    Some(ReleaseAsset {
                        name: item.get("name")?.as_str()?.to_string(),
                        url: item.get("browser_download_url")?.as_str()?.to_string(),
                        size: item.get("size").and_then(|size| size.as_u64()).unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(ReleaseInfo {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        tag,
        page_url,
        assets,
    })
}

fn agent_with_redirects(redirects: u32) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(30))
        .redirects(redirects)
        .user_agent(concat!(
            "RustEx/",
            env!("CARGO_PKG_VERSION"),
            " (+https://github.com/borhanrahi/rustex)"
        ))
        .build()
}

fn agent() -> ureq::Agent {
    agent_with_redirects(5)
}

/// Build a release from its tag page URL, e.g.
/// `https://github.com/borhanrahi/rustex/releases/tag/v0.2.0`.
///
/// The Windows installer name is fixed by the Inno Setup script
/// (`RustEx-Setup-<version>.exe`), so its download URL follows from the tag.
/// The size is unknown here; callers already handle `0` as "not shown".
fn release_from_tag_url(url: &str) -> Option<ReleaseInfo> {
    let marker = "/releases/tag/";
    let start = url.find(marker)? + marker.len();
    let tag = url[start..]
        .split(['/', '?', '#'])
        .next()?
        .trim()
        .to_string();
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    if tag.is_empty() || version.is_empty() {
        return None;
    }
    let asset_name = format!("RustEx-Setup-{version}.exe");
    Some(ReleaseInfo {
        version,
        page_url: format!("https://github.com/{REPOSITORY}/releases/tag/{tag}"),
        assets: vec![ReleaseAsset {
            url: format!("https://github.com/{REPOSITORY}/releases/download/{tag}/{asset_name}"),
            name: asset_name,
            size: 0,
        }],
        tag,
    })
}

/// The newest release via the GitHub API. Unauthenticated API calls share a
/// 60/hour quota per IP, which a busy or shared network exhausts quickly
/// (HTTP 403); the caller falls back to [`fetch_latest_web`] in that case.
fn fetch_latest_api() -> Result<ReleaseInfo, String> {
    let url = format!("https://api.github.com/repos/{REPOSITORY}/releases/latest");
    let response = agent()
        .get(&url)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|error| match error {
            ureq::Error::Status(403, _) | ureq::Error::Status(429, _) => {
                "Update check failed: GitHub rate limit exceeded, try again later".to_string()
            }
            other => format!("Update check failed: {other}"),
        })?;
    let text = response
        .into_string()
        .map_err(|error| format!("Update check failed: {error}"))?;
    parse_release(&text).ok_or_else(|| "Update check failed: unexpected reply".to_string())
}

/// The newest release via the web redirect: `/releases/latest` answers with
/// a redirect to the tag page and is not bound by the API quota.
fn fetch_latest_web() -> Result<ReleaseInfo, String> {
    let url = format!("https://github.com/{REPOSITORY}/releases/latest");
    let response = agent_with_redirects(0)
        .get(&url)
        .call()
        .map_err(|error| format!("Update check failed: {error}"))?;
    let location = response
        .header("location")
        .ok_or_else(|| "Update check failed: unexpected reply".to_string())?;
    release_from_tag_url(location)
        .ok_or_else(|| "Update check failed: unexpected reply".to_string())
}

/// The newest release from GitHub. Network and API failures come back as a
/// short message; the caller stays silent about them.
pub fn fetch_latest() -> Result<ReleaseInfo, String> {
    match fetch_latest_api() {
        Ok(release) => Ok(release),
        Err(api_error) => fetch_latest_web().map_err(|_| api_error),
    }
}

/// Download `url` to `path`, replacing whatever was there.
pub fn download(url: &str, path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    }
    let response = agent()
        .get(url)
        .call()
        .map_err(|error| format!("Download failed: {error}"))?;
    let mut reader = response.into_reader();
    let mut file = std::fs::File::create(path)
        .map_err(|error| format!("Could not create {}: {error}", path.display()))?;
    std::io::copy(&mut reader, &mut file)
        .map(|_| ())
        .map_err(|error| format!("Download failed: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically_not_as_text() {
        assert!(is_newer("v0.2.0", "0.1.10"));
        assert!(is_newer("0.1.11", "0.1.10"));
        assert!(!is_newer("0.1.10", "0.1.10"));
        assert!(!is_newer("0.1.9", "0.1.10"));
        assert!(is_newer("1.0.0", "0.99.99"));
    }

    #[test]
    fn release_json_yields_version_and_setup_asset() {
        let json = r#"{
            "tag_name": "v0.2.0",
            "html_url": "https://github.com/borhanrahi/rustex/releases/tag/v0.2.0",
            "assets": [
                {"name": "rustex-windows-x64.exe", "browser_download_url": "https://example.com/portable.exe", "size": 10},
                {"name": "RustEx-Setup-0.2.0.exe", "browser_download_url": "https://example.com/setup.exe", "size": 20}
            ]
        }"#;
        let release = parse_release(json).expect("release");
        assert_eq!(release.version, "0.2.0");
        assert_eq!(release.tag, "v0.2.0");
        assert_eq!(
            release.installer().map(|asset| asset.name.as_str()),
            Some("RustEx-Setup-0.2.0.exe")
        );
        assert_eq!(release.installer().map(|asset| asset.size), Some(20));
    }

    #[test]
    fn a_release_without_assets_still_parses() {
        let release = parse_release(r#"{"tag_name": "v1.0.0"}"#).expect("release");
        assert_eq!(release.version, "1.0.0");
        assert!(release.installer().is_none());
        assert!(parse_release("not json").is_none());
    }

    #[test]
    fn tag_url_yields_version_and_predicted_setup_asset() {
        let release =
            release_from_tag_url("https://github.com/borhanrahi/rustex/releases/tag/v0.1.26")
                .expect("release");
        assert_eq!(release.version, "0.1.26");
        assert_eq!(release.tag, "v0.1.26");
        assert_eq!(
            release.page_url,
            "https://github.com/borhanrahi/rustex/releases/tag/v0.1.26"
        );
        let asset = release.installer().expect("setup asset");
        assert_eq!(asset.name, "RustEx-Setup-0.1.26.exe");
        assert_eq!(
            asset.url,
            "https://github.com/borhanrahi/rustex/releases/download/v0.1.26/RustEx-Setup-0.1.26.exe"
        );
        assert_eq!(asset.size, 0);
    }

    #[test]
    fn tag_url_tolerates_query_and_relative_forms() {
        let release = release_from_tag_url("/borhanrahi/rustex/releases/tag/v1.2.3/notes?x=1#top")
            .expect("release");
        assert_eq!(release.version, "1.2.3");
        assert!(
            release_from_tag_url("https://github.com/borhanrahi/rustex/releases/latest").is_none()
        );
        assert!(
            release_from_tag_url("https://github.com/borhanrahi/rustex/releases/tag/").is_none()
        );
        assert!(release_from_tag_url("").is_none());
    }

    #[test]
    fn checks_wait_a_week() {
        let now = 1_000_000_000u64;
        assert!(!check_due(now - 60, now));
        assert!(!check_due(now - CHECK_INTERVAL + 1, now));
        assert!(check_due(now - CHECK_INTERVAL, now));
        assert!(check_due(0, now));
    }

    #[test]
    #[ignore = "needs network access to the GitHub API"]
    fn live_release_fetch_parses() {
        let release = fetch_latest().expect("live release");
        assert!(!release.version.is_empty());
        assert!(release.tag.starts_with('v'));
        assert!(
            release.installer().is_some(),
            "release should ship the Windows setup exe"
        );
    }
}
