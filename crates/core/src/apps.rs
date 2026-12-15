use serde::{Deserialize, Serialize};

/// Where an application was installed from: the machine or the current user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InstallScope {
    Machine,
    User,
}

/// One entry from the Windows uninstall inventory (or another app source).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledApp {
    /// Stable identity: the registry key path, MSI product code, or package id.
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub publisher: Option<String>,
    pub install_location: Option<String>,
    pub uninstall_string: Option<String>,
    pub quiet_uninstall_string: Option<String>,
    pub install_date: Option<String>,
    /// Size in bytes, when the vendor reports one.
    pub estimated_size: Option<u64>,
    pub scope: InstallScope,
}

impl InstalledApp {
    /// The command that removes this app, preferring the quiet variant when asked.
    pub fn uninstall_command(&self, quiet: bool) -> Option<String> {
        let raw = if quiet {
            self.quiet_uninstall_string
                .as_ref()
                .or(self.uninstall_string.as_ref())
        } else {
            self.uninstall_string.as_ref()
        }?;
        Some(normalize_uninstall_command(raw))
    }
}

/// True for OS components and redistributables that should not be removed
/// casually - the uninstaller lists them in a separate tab.
pub fn is_system_app(app: &InstalledApp) -> bool {
    const MARKERS: [&str; 12] = [
        "microsoft visual c++",
        "microsoft .net",
        ".net runtime",
        "windows software development kit",
        "windows sdk",
        "microsoft edge update",
        "microsoft edge webview",
        "microsoft windows desktop runtime",
        "update for windows",
        "windows driver package",
        "microsoft update health",
        "windows app",
    ];
    let name = app.name.to_lowercase();
    if MARKERS.iter().any(|marker| name.contains(marker)) {
        return true;
    }
    let publisher = app.publisher.as_deref().unwrap_or("").to_lowercase();
    if publisher.contains("microsoft")
        && (name.contains("windows") || name.contains("redistributable"))
    {
        return true;
    }
    let windows_dir = std::env::var("WINDIR")
        .unwrap_or_else(|_| "C:\\Windows".to_string())
        .to_lowercase();
    app.install_location
        .as_deref()
        .map(|location| location.to_lowercase().starts_with(&windows_dir))
        .unwrap_or(false)
}

/// MSI uninstall entries are often stored as `/I{product-code}` (modify).
/// Turn those into `/X{product-code}` (remove); leave everything else alone.
pub fn normalize_uninstall_command(raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_lowercase();
    if lower.contains("msiexec") {
        if let Some(position) = lower.find("/i{") {
            let mut command = String::with_capacity(trimmed.len());
            command.push_str(&trimmed[..position]);
            command.push_str("/X{");
            command.push_str(&trimmed[position + 3..]);
            return command;
        }
        if let Some(position) = lower.find("/i ") {
            let mut command = String::with_capacity(trimmed.len());
            command.push_str(&trimmed[..position]);
            command.push_str("/X ");
            command.push_str(&trimmed[position + 3..]);
            return command;
        }
    }
    trimmed.to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LeftoverKind {
    File,
    Registry,
}

/// One thing an app left behind (or still owns) on disk or in the registry.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Leftover {
    pub path: String,
    pub kind: LeftoverKind,
    pub size: u64,
    /// 0-100: how sure we are that this belongs to the app.
    pub confidence: u8,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeftoverReport {
    pub app_id: String,
    pub app_name: String,
    pub items: Vec<Leftover>,
    pub total_size: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn msi_modify_becomes_remove() {
        assert_eq!(
            normalize_uninstall_command("MsiExec.exe /I{11111111-2222-3333-4444-555555555555}"),
            "MsiExec.exe /X{11111111-2222-3333-4444-555555555555}"
        );
        assert_eq!(
            normalize_uninstall_command("msiexec /i {AAAA} /qn"),
            "msiexec /X {AAAA} /qn"
        );
    }

    #[test]
    fn ordinary_uninstallers_are_untouched() {
        assert_eq!(
            normalize_uninstall_command(r#""C:\Program Files\App\uninstall.exe" /S"#),
            r#""C:\Program Files\App\uninstall.exe" /S"#
        );
    }
}

#[cfg(test)]
mod system_tests {
    use super::*;

    fn app(name: &str, publisher: &str, location: Option<&str>) -> InstalledApp {
        InstalledApp {
            id: name.into(),
            name: name.into(),
            version: None,
            publisher: Some(publisher.into()),
            install_location: location.map(str::to_string),
            uninstall_string: None,
            quiet_uninstall_string: None,
            install_date: None,
            estimated_size: None,
            scope: InstallScope::Machine,
        }
    }

    #[test]
    fn system_components_are_separated_from_normal_apps() {
        assert!(is_system_app(&app(
            "Microsoft Visual C++ 2015-2022 Redistributable",
            "Microsoft Corporation",
            None
        )));
        assert!(is_system_app(&app(
            "Some Tool",
            "Acme",
            Some("C:\\Windows\\System32")
        )));
        assert!(!is_system_app(&app(
            "Blender 4.3",
            "Blender Foundation",
            Some("C:\\Program Files\\Blender")
        )));
    }
}