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
    /// The vendor's registered `DisplayIcon` value, when there is one.
    pub display_icon: Option<String>,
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

/// Split a stored uninstall string into an executable and its arguments.
///
/// Windows stores these as one raw string, often quoted, so running them
/// through `cmd /C` mangles the quotes. Splitting lets us spawn the program
/// directly.
pub fn split_uninstall_command(raw: &str) -> Option<(String, Vec<String>)> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let (program, rest) = if let Some(after_quote) = raw.strip_prefix('"') {
        let end = after_quote.find('"')?;
        (
            after_quote[..end].to_string(),
            after_quote[end + 1..].trim().to_string(),
        )
    } else {
        let lower = raw.to_lowercase();
        let split = [".exe", ".com", ".bat", ".cmd"]
            .iter()
            .filter_map(|extension| lower.find(extension).map(|index| index + extension.len()))
            .min()
            .unwrap_or_else(|| raw.find(char::is_whitespace).unwrap_or(raw.len()));
        (raw[..split].to_string(), raw[split..].trim().to_string())
    };
    if program.is_empty() {
        return None;
    }
    Some((program, split_args(&rest)))
}

fn split_args(rest: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for character in rest.chars() {
        match character {
            '"' => quoted = !quoted,
            ' ' | '\t' if !quoted => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(character),
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LeftoverKind {
    File,
    Registry,
}

/// How hard the leftover scan looks, as the uninstall dialog offers it.
/// Safe only trusts what the app itself declares; Moderate adds name matches;
/// Advanced also shows weak matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScanMode {
    Safe,
    Moderate,
    Advanced,
}

impl Default for ScanMode {
    fn default() -> Self {
        Self::Moderate
    }
}

impl ScanMode {
    pub const ALL: [ScanMode; 3] = [ScanMode::Safe, ScanMode::Moderate, ScanMode::Advanced];

    pub fn label(self) -> &'static str {
        match self {
            Self::Safe => "Safe",
            Self::Moderate => "Moderate",
            Self::Advanced => "Advanced",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Safe => "Only what the app declared: its own folder and registry keys.",
            Self::Moderate => "Adds folders and keys whose names match the app. The default.",
            Self::Advanced => {
                "Also shows weak matches, like folders that only share the publisher."
            }
        }
    }

    /// The lowest confidence this depth reports.
    pub fn minimum_confidence(self) -> u8 {
        match self {
            Self::Safe => 90,
            Self::Moderate => 60,
            Self::Advanced => 1,
        }
    }
}

/// How sure the scanner is that a leftover belongs to the app, as the review
/// groups them. Only the first two are ever pre-selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftoverTier {
    Certain,
    Likely,
    Possible,
}

impl LeftoverTier {
    pub fn label(self) -> &'static str {
        match self {
            Self::Certain => "Certain",
            Self::Likely => "Likely",
            Self::Possible => "Possible",
        }
    }

    pub fn all() -> [LeftoverTier; 3] {
        [Self::Certain, Self::Likely, Self::Possible]
    }
}

impl Leftover {
    pub fn tier(&self) -> LeftoverTier {
        match self.confidence {
            90..=u8::MAX => LeftoverTier::Certain,
            60..=89 => LeftoverTier::Likely,
            _ => LeftoverTier::Possible,
        }
    }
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
    fn uninstall_commands_split_into_program_and_arguments() {
        assert_eq!(
            split_uninstall_command(r#""C:\Program Files\Glacier Dock\uninstall.exe""#),
            Some((
                r"C:\Program Files\Glacier Dock\uninstall.exe".to_string(),
                vec![]
            ))
        );
        assert_eq!(
            split_uninstall_command(r#""C:\Program Files\App\unins000.exe" /SILENT"#),
            Some((
                r"C:\Program Files\App\unins000.exe".to_string(),
                vec!["/SILENT".to_string()]
            ))
        );
        assert_eq!(
            split_uninstall_command(r"C:\Tools\uninstall.exe /S"),
            Some((
                r"C:\Tools\uninstall.exe".to_string(),
                vec!["/S".to_string()]
            ))
        );
        assert_eq!(
            split_uninstall_command("MsiExec.exe /X{1111}"),
            Some(("MsiExec.exe".to_string(), vec!["/X{1111}".to_string()]))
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
            display_icon: None,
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
