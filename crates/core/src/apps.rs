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
