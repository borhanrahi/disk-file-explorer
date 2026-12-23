//! Safety guards for Deep Clean: paths no rule may touch, plus user
//! exclusions that add to the list instead of replacing it.

use std::path::{Path, PathBuf};

/// Folders nothing may be removed from, whatever a rule says. Lowercase
/// substrings of a forward-slashed path, each wrapped in slashes.
pub const PROTECTED: [&str; 31] = [
    "/system volume information/",
    "/$recycle.bin/",
    "/windows/system32/",
    "/windows/syswow64/",
    "/windows/winsxs/",
    "/windows/servicing/",
    "/windows/security/",
    "/windows/installer/",
    "/windows/registration/",
    "/windows/assembly/",
    "/windows/boot/",
    "/windows/fonts/",
    "/windows/inf/",
    "/windows/drivers/",
    "/windows/resources/",
    "/windows/explorer/",
    "/windows/globalization/",
    "/windows/help/",
    "/windows/ime/",
    "/windows/media/",
    "/windows/migration/",
    "/windows/panther/",
    "/windows/schemas/",
    "/windows/shellnew/",
    "/windows/web/",
    "/program files/windowsapps/",
    "/programdata/microsoft/crypto/",
    "/users/default/",
    "/users/all users/",
    "/recovery/",
    "/$windows.~bt/sources/",
];

/// User folders that are never cleaned, even by a name match: these hold the
/// user's own files, not caches.
const USER_FOLDERS: [&str; 7] = [
    "/documents/",
    "/desktop/",
    "/pictures/",
    "/videos/",
    "/music/",
    "/downloads/",
    "/favorites/",
];

/// The file a user's own exclusions live in, one path or glob per line.
pub fn exclusions_file() -> Option<PathBuf> {
    crate::data_dir().map(|dir| dir.join("clean_exclusions.txt"))
}

/// Every user exclusion. Missing file simply means none.
pub fn user_exclusions() -> Vec<String> {
    let Some(path) = exclusions_file() else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// Replace the user's exclusion list.
pub fn set_user_exclusions(lines: &[String]) -> Result<(), String> {
    let path = exclusions_file().ok_or("No local data directory")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let body = lines
        .iter()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(path, body).map_err(|error| error.to_string())
}

fn normalized(path: &Path) -> String {
    format!(
        "/{}/",
        path.to_string_lossy().replace('\\', "/").to_lowercase()
    )
}

/// True when `path` sits inside a protected folder or the user's own files.
pub fn is_protected(path: &Path, exclusions: &[String]) -> bool {
    protected_default(path) || excluded(path, exclusions)
}

/// The built-in guards alone, before user exclusions.
pub fn protected_default(path: &Path) -> bool {
    if is_root_or_profile(path) {
        return true;
    }
    let text = normalized(path);
    PROTECTED.iter().any(|pattern| text.contains(pattern))
        || USER_FOLDERS.iter().any(|pattern| text.contains(pattern))
}

/// True when `path` matches one of the user's exclusions (a path prefix or a
/// `*` wildcard pattern, case-insensitive).
pub fn excluded(path: &Path, exclusions: &[String]) -> bool {
    let target = path
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase();
    exclusions.iter().any(|raw| {
        let pattern = raw
            .trim()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase();
        if pattern.is_empty() {
            return false;
        }
        if pattern.contains('*') || pattern.contains('?') {
            wildcard_match(&pattern, &target)
        } else {
            target == pattern || target.starts_with(&format!("{pattern}\\"))
        }
    })
}

/// A drive root, the profile root, or one of the user's top folders itself -
/// never something to delete wholesale.
fn is_root_or_profile(path: &Path) -> bool {
    let text = path.to_string_lossy().replace('/', "\\");
    let trimmed = text.trim_end_matches('\\');
    // "C:" or "" or "\\\\server\\share"
    if trimmed.len() <= 2 || text == "\\" {
        return true;
    }
    let lower = trimmed.to_lowercase();
    for variable in [
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "PROGRAMDATA",
        "PROGRAMFILES",
        "PROGRAMFILES(X86)",
        "WINDIR",
    ] {
        if let Ok(value) = std::env::var(variable) {
            let root = value.trim_end_matches('\\').to_lowercase();
            if root == lower {
                return true;
            }
        }
    }
    false
}

/// `*` and `?` matching on lowercase text.
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0usize, 0usize);
    let (mut star, mut mark) = (usize::MAX, 0usize);
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = p;
            mark = t;
            p += 1;
        } else if star != usize::MAX {
            p = star + 1;
            mark += 1;
            t = mark;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_folders_and_user_files_are_protected() {
        assert!(protected_default(Path::new(r"C:\Windows\System32\drivers")));
        assert!(protected_default(Path::new(
            r"C:\Program Files\WindowsApps\foo"
        )));
        assert!(protected_default(Path::new(
            r"C:\Users\me\Documents\report.docx"
        )));
        assert!(protected_default(Path::new(r"C:\")));
        assert!(!protected_default(Path::new(
            r"C:\Users\me\AppData\Local\Temp\x"
        )));
        assert!(!protected_default(Path::new(
            r"C:\Users\me\AppData\Local\Google\Chrome\User Data\Default\Cache\data_0"
        )));
    }

    #[test]
    fn user_exclusions_add_to_the_defaults() {
        let exclusions = vec![r"C:\Users\me\AppData\Local\Temp\keep".to_string()];
        assert!(is_protected(
            Path::new(r"C:\Users\me\AppData\Local\Temp\keep\a.txt"),
            &exclusions
        ));
        assert!(!is_protected(
            Path::new(r"C:\Users\me\AppData\Local\Temp\other.txt"),
            &exclusions
        ));
        // Defaults still hold beside the user list.
        assert!(is_protected(
            Path::new(r"C:\Windows\System32\x.dll"),
            &exclusions
        ));
    }

    #[test]
    fn wildcard_exclusions_work() {
        let exclusions = vec![r"c:\users\me\appdata\local\temp\*.log".to_string()];
        assert!(excluded(
            Path::new(r"C:\Users\me\AppData\Local\Temp\a.log"),
            &exclusions
        ));
        assert!(!excluded(
            Path::new(r"C:\Users\me\AppData\Local\Temp\a.txt"),
            &exclusions
        ));
    }

    #[test]
    fn wildcards_match() {
        assert!(wildcard_match("*.log", "abc.log"));
        assert!(wildcard_match("thumbcache_*.db", "thumbcache_256.db"));
        assert!(wildcard_match("a?c", "abc"));
        assert!(!wildcard_match("*.log", "abc.txt"));
    }
}
