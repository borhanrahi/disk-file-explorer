/// One program that starts with Windows.
#[derive(Debug, Clone)]
pub struct StartupEntry {
    pub name: String,
    pub command: String,
    /// Human label for where it lives: `HKCU Run`, `Startup folder`, ...
    pub source: String,
    /// Registry path plus value name, or the full file path.
    pub location: String,
    /// Whether Windows will actually run it at sign-in (StartupApproved).
    pub enabled: bool,
}
