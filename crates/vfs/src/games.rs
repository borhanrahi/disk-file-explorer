//! Game libraries: Steam, Epic and GOG install games without ever writing an
//! uninstall registry entry, so the uninstaller has to read the launchers.
//!
//! Every reader is split from the filesystem: the parsers take text and return
//! plain values so they can be tested against fixtures.

use dfe_core::{InstallScope, InstalledApp};

/// Every game found across the installed launchers.
pub fn game_apps() -> Vec<InstalledApp> {
    #[allow(unused_mut)]
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        steam_apps(&mut out);
        epic_apps(&mut out);
        gog_apps(&mut out);
    }
    out
}

/// Steam: `libraryfolders.vdf` names the libraries, each library holds one
/// `appmanifest_<id>.acf` per installed game.
#[cfg(windows)]
fn steam_apps(out: &mut Vec<InstalledApp>) {
    let Some(root) = steam_root() else {
        return;
    };
    let mut libraries = vec![root.clone()];
    let vdf = std::fs::read_to_string(root.join("steamapps").join("libraryfolders.vdf"));
    if let Ok(text) = vdf {
        for path in vdf_paths(&text) {
            let path = std::path::PathBuf::from(path);
            if !libraries.iter().any(|known| known == &path) {
                libraries.push(path);
            }
        }
    }
    out.extend(steam_apps_in(&libraries));
}

#[cfg(windows)]
fn steam_root() -> Option<std::path::PathBuf> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};

    let user = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(r"Software\Valve\Steam", KEY_READ)
        .ok()
        .and_then(|key| key.get_value::<String, _>("SteamPath").ok());
    let machine = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SOFTWARE\WOW6432Node\Valve\Steam", KEY_READ)
        .ok()
        .and_then(|key| key.get_value::<String, _>("InstallPath").ok());
    let path = user.or(machine)?;
    let path = std::path::PathBuf::from(path.replace('/', "\\"));
    path.is_dir().then_some(path)
}

/// Every `"path" "D:\\SteamLibrary"` line in a `libraryfolders.vdf`.
pub(crate) fn vdf_paths(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let (key, value) = quoted_pair(line)?;
            key.eq_ignore_ascii_case("path").then_some(value)
        })
        .filter(|path| !path.is_empty())
        .collect()
}

/// The value of one key in a flat VDF/ACF block.
pub(crate) fn vdf_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (name, value) = quoted_pair(line)?;
        name.eq_ignore_ascii_case(key).then_some(value)
    })
}

/// `"key" "value"` → (key, value). Quotes inside the value are dropped, which
/// is what Windows paths in these files need.
fn quoted_pair(line: &str) -> Option<(String, String)> {
    let mut quoted = line.split('"').skip(1).step_by(2);
    let key = quoted.next()?.trim().to_string();
    let value = quoted.next()?.trim().to_string();
    if key.is_empty() {
        None
    } else {
        Some((key, value))
    }
}

/// Read every `appmanifest_*.acf` in the given libraries.
pub(crate) fn steam_apps_in(libraries: &[std::path::PathBuf]) -> Vec<InstalledApp> {
    let mut out = Vec::new();
    for library in libraries {
        let common = library.join("steamapps").join("common");
        let Ok(entries) = std::fs::read_dir(library.join("steamapps")) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.to_lowercase().starts_with("appmanifest_") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            if let Some(app) = steam_app_from_manifest(&text, &common) {
                out.push(app);
            }
        }
    }
    out
}

/// One `appmanifest_<id>.acf`. Kept separate so it is testable.
pub(crate) fn steam_app_from_manifest(
    text: &str,
    common: &std::path::Path,
) -> Option<InstalledApp> {
    let app_id = vdf_value(text, "appid")?;
    let name = vdf_value(text, "name")?;
    // Launcher plumbing, not games the user installed.
    let lower = name.to_lowercase();
    if lower.contains("redistributable") || lower.contains("runtime") || lower.contains("proton") {
        return None;
    }
    let install_dir = vdf_value(text, "installdir").unwrap_or_else(|| name.clone());
    let size = vdf_value(text, "SizeOnDisk").and_then(|value| value.parse::<u64>().ok());
    let location = common.join(&install_dir).to_string_lossy().to_string();
    Some(InstalledApp {
        id: format!("steam:{app_id}"),
        name,
        version: None,
        publisher: Some("Steam".to_string()),
        install_location: Some(location),
        uninstall_string: Some(format!("cmd /c start steam://uninstall/{app_id}")),
        quiet_uninstall_string: None,
        install_date: None,
        estimated_size: size,
        display_icon: None,
        scope: InstallScope::Machine,
    })
}

/// Epic: the launcher writes one JSON file listing every installed app.
#[cfg(windows)]
fn epic_apps(out: &mut Vec<InstalledApp>) {
    let manifest =
        std::path::Path::new(r"C:\ProgramData\Epic\UnrealEngineLauncher\LauncherInstalled.dat");
    if let Ok(text) = std::fs::read_to_string(manifest) {
        out.extend(epic_apps_from_json(&text));
    }
}

pub(crate) fn epic_apps_from_json(text: &str) -> Vec<InstalledApp> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let Some(list) = value
        .get("InstallationList")
        .and_then(|list| list.as_array())
    else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|item| {
            let location = item.get("InstallLocation")?.as_str()?.trim();
            let app_name = item.get("AppName")?.as_str()?.trim();
            if location.is_empty() || app_name.is_empty() {
                return None;
            }
            let version = item
                .get("AppVersion")
                .and_then(|value| value.as_str())
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            Some(InstalledApp {
                id: format!("epic:{app_name}"),
                name: app_name.to_string(),
                version,
                publisher: Some("Epic Games".to_string()),
                install_location: Some(location.to_string()),
                // The launcher owns the files; hand the removal back to it.
                uninstall_string: Some(format!(
                    "cmd /c start com.epicgames.launcher://apps/{app_name}?action=uninstall"
                )),
                quiet_uninstall_string: None,
                install_date: None,
                estimated_size: None,
                display_icon: None,
                scope: InstallScope::Machine,
            })
        })
        .collect()
}

/// GOG: one registry key per game, under both views and both hives.
#[cfg(windows)]
fn gog_apps(out: &mut Vec<InstalledApp>) {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};

    const GAMES: &str = r"Software\GOG.com\Games";
    const GAMES_32: &str = r"Software\WOW6432Node\GOG.com\Games";
    let roots = [
        (RegKey::predef(HKEY_LOCAL_MACHINE), GAMES),
        (RegKey::predef(HKEY_LOCAL_MACHINE), GAMES_32),
        (RegKey::predef(HKEY_CURRENT_USER), GAMES),
        (RegKey::predef(HKEY_CURRENT_USER), GAMES_32),
    ];
    for (root, path) in roots {
        let Ok(games) = root.open_subkey_with_flags(path, KEY_READ) else {
            continue;
        };
        for id in games.enum_keys().flatten() {
            let Ok(key) = games.open_subkey_with_flags(&id, KEY_READ) else {
                continue;
            };
            let name: String = key.get_value("gameName").unwrap_or_default();
            let location: String = key.get_value("path").unwrap_or_default();
            if name.trim().is_empty() || location.trim().is_empty() {
                continue;
            }
            let version = key
                .get_value::<String, _>("version")
                .ok()
                .filter(|value| !value.is_empty());
            out.push(InstalledApp {
                id: format!("gog:{id}"),
                name,
                version,
                publisher: Some("GOG".to_string()),
                install_location: Some(location),
                // Galaxy is the only thing that knows how to uninstall these;
                // without it the app falls back to removing the folder.
                uninstall_string: None,
                quiet_uninstall_string: None,
                install_date: None,
                estimated_size: None,
                display_icon: None,
                scope: InstallScope::Machine,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{epic_apps_from_json, steam_app_from_manifest, vdf_paths, vdf_value};

    #[test]
    fn library_folders_are_read() {
        let text = r#""libraryfolders"
{
	"0"
	{
		"path"		"C:\Program Files (x86)\Steam"
	}
	"1"
	{
		"path"		"D:\SteamLibrary"
	}
}"#;
        assert_eq!(
            vdf_paths(text),
            vec![
                r"C:\Program Files (x86)\Steam".to_string(),
                r"D:\SteamLibrary".to_string()
            ]
        );
    }

    #[test]
    fn an_app_manifest_becomes_a_game() {
        let text = r#""AppState"
{
	"appid"		"730"
	"name"		"Counter-Strike 2"
	"installdir"		"Counter-Strike Global Offensive"
	"SizeOnDisk"		"38123456789"
}"#;
        let app = steam_app_from_manifest(
            text,
            std::path::Path::new(r"D:\SteamLibrary\steamapps\common"),
        )
        .unwrap();
        assert_eq!(app.name, "Counter-Strike 2");
        assert_eq!(app.id, "steam:730");
        assert_eq!(app.estimated_size, Some(38_123_456_789));
        assert_eq!(
            app.install_location.as_deref(),
            Some(r"D:\SteamLibrary\steamapps\common\Counter-Strike Global Offensive")
        );
        assert!(
            app.uninstall_string
                .unwrap()
                .contains("steam://uninstall/730")
        );
    }

    #[test]
    fn steam_plumbing_is_not_a_game() {
        let text = "\"appid\" \"228980\"\n\"name\" \"Steamworks Common Redistributables\"\n";
        assert!(steam_app_from_manifest(text, std::path::Path::new("C:\\")).is_none());
    }

    #[test]
    fn the_acf_reader_finds_one_key() {
        let text = "\"appid\"\t\t\"440\"\n\"name\"\t\t\"Team Fortress 2\"\n";
        assert_eq!(vdf_value(text, "appid").as_deref(), Some("440"));
        assert_eq!(vdf_value(text, "missing"), None);
    }

    #[test]
    fn epic_installations_are_read() {
        let text = r#"{"InstallationList":[
            {"InstallLocation":"C:\\Program Files\\Epic Games\\Fortnite",
             "AppName":"Fortnite","AppVersion":"++Fortnite+Release-33.0"},
            {"InstallLocation":"","AppName":"Broken","AppVersion":""}
        ]}"#;
        let apps = epic_apps_from_json(text);
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name, "Fortnite");
        assert_eq!(apps[0].id, "epic:Fortnite");
        assert_eq!(apps[0].version.as_deref(), Some("++Fortnite+Release-33.0"));
    }

    #[test]
    fn a_broken_epic_file_is_just_empty() {
        assert!(epic_apps_from_json("not json").is_empty());
    }
}
