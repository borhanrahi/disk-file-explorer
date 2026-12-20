//! Opt-in shell integration: the "Open in Disk File Explorer" entries in the
//! folder, drive and background right-click menus.
//!
//! Everything lives under HKCU, so no administrator rights are needed and
//! turning it off removes exactly what it added. Windows does not let a third
//! party replace Explorer as the system file manager, so this is the supported
//! way to make the app the one you can reach from anywhere.

/// The registry key name of our entries.
const KEY: &str = "DiskFileExplorer";

/// The shell roots we register under, in the order the placeholders below
/// match: item, background, drive.
const ROOTS: [&str; 3] = [
    r"Directory\shell",
    r"Directory\Background\shell",
    r"Drive\shell",
];

/// True when the context menu entries are registered.
#[cfg(windows)]
pub fn explorer_menu_registered() -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let base = format!(r"Software\Classes\{}\{KEY}", ROOTS[0]);
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(base).is_ok()
}

/// Add or remove the context menu entries.
#[cfg(windows)]
pub fn set_explorer_menu(enabled: bool) -> Result<(), String> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let root = RegKey::predef(HKEY_CURRENT_USER);
    for (index, shell) in ROOTS.iter().enumerate() {
        let base = format!(r"Software\Classes\{shell}\{KEY}");
        if !enabled {
            let _ = root.delete_subkey_all(&base);
            continue;
        }
        let exe = std::env::current_exe()
            .map_err(|error| error.to_string())?
            .to_string_lossy()
            .to_string();
        let (key, _) = root
            .create_subkey(&base)
            .map_err(|error| error.to_string())?;
        key.set_value("", &"Open in Disk File Explorer".to_string())
            .map_err(|error| error.to_string())?;
        key.set_value("Icon", &exe)
            .map_err(|error| error.to_string())?;
        let (command, _) = root
            .create_subkey(format!(r"{base}\command"))
            .map_err(|error| error.to_string())?;
        // %1 is the clicked item, %V the folder behind the background menu.
        let placeholder = if index == 1 { "%V" } else { "%1" };
        command
            .set_value("", &format!("\"{exe}\" \"{placeholder}\""))
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn explorer_menu_registered() -> bool {
    false
}

#[cfg(not(windows))]
pub fn set_explorer_menu(_enabled: bool) -> Result<(), String> {
    Err("Explorer integration is Windows-only".to_string())
}
