//! What must never be offered for removal.
//!
//! An uninstaller list that offers Windows components is one click away from
//! breaking the machine. These rules are deliberately narrow and checked by
//! the install location, so a real third-party app is never hidden.

use dfe_core::InstalledApp;

/// Lowercase substrings of a backslash path, and why they are untouchable.
const PROTECTED: [(&str, &str); 5] = [
    ("\\windows\\", "Part of Windows"),
    ("\\windowsapps\\", "Managed by Windows"),
    (
        "\\common files\\microsoft shared\\",
        "Shared Microsoft component",
    ),
    ("\\$windows.~bt\\", "Windows upgrade files"),
    ("\\$windows.~ws\\", "Windows upgrade files"),
];

/// Why this app must not be removed from the app list, if it must not.
pub fn protected_reason(app: &InstalledApp) -> Option<&'static str> {
    let location = app
        .install_location
        .as_deref()?
        .replace('/', "\\")
        .to_lowercase();
    PROTECTED
        .iter()
        .find(|(pattern, _)| location.contains(pattern))
        .map(|(_, reason)| *reason)
}

#[cfg(test)]
mod tests {
    use super::protected_reason;

    fn app(location: &str) -> dfe_core::InstalledApp {
        dfe_core::InstalledApp {
            id: "test".to_string(),
            name: "Test".to_string(),
            version: None,
            publisher: None,
            install_location: Some(location.to_string()),
            uninstall_string: None,
            quiet_uninstall_string: None,
            install_date: None,
            estimated_size: None,
            display_icon: None,
            scope: dfe_core::InstallScope::Machine,
        }
    }

    #[test]
    fn windows_and_store_components_are_protected() {
        assert!(protected_reason(&app(r"C:\Windows\System32\thing")).is_some());
        assert!(protected_reason(&app(r"C:\Program Files\WindowsApps\Microsoft.Foo")).is_some());
        assert!(protected_reason(&app(r"C:\Program Files\MyApp")).is_none());
        assert!(protected_reason(&app("")).is_none());
    }
}
