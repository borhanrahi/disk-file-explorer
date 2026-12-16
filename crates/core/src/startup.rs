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
    /// True when this app can flip the decision and remove the entry: the Run
    /// keys and the Startup folders. Scheduled tasks, services, Store startup
    /// tasks and policy values are listed read-only instead.
    pub manageable: bool,
    /// Where to switch a read-only entry, for the row's note.
    pub note: Option<String>,
}

impl StartupEntry {
    /// A read-only entry, with the place that can actually switch it.
    pub fn read_only(
        name: String,
        command: String,
        source: &str,
        location: String,
        enabled: bool,
        note: &str,
    ) -> Self {
        Self {
            name,
            command,
            source: source.to_string(),
            location,
            enabled,
            manageable: false,
            note: Some(note.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::StartupEntry;

    #[test]
    fn a_read_only_entry_says_where_to_switch_it() {
        let entry = StartupEntry::read_only(
            "Agent".to_string(),
            r"C:\Tools\agent.exe".to_string(),
            "Scheduled task",
            "Agent".to_string(),
            false,
            "Switch it in Task Scheduler (taskschd.msc)",
        );
        assert!(!entry.manageable);
        assert!(!entry.enabled);
        assert!(entry.note.unwrap().contains("Task Scheduler"));
    }
}
