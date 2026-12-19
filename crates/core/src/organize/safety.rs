//! Safety checks for a planned target. The organizer never overwrites and
//! never deletes permanently: a target is either new, or the step is refused.

use std::path::{Component, Path, PathBuf};

const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Why a target is unusable, or `None` when it is safe.
///
/// `must_stay_in_root` is set for template moves: the expanded folder may
/// never climb out of the organized folder with `..`.
pub fn target_problem(
    root: &str,
    source: &str,
    target: &Path,
    must_stay_in_root: bool,
) -> Option<String> {
    if target.as_os_str().is_empty() {
        return Some("The target name is empty".to_string());
    }
    let target = normalize(target);
    let source = normalize(Path::new(source));
    if same_path(&target, &source) {
        return Some("The file is already there".to_string());
    }
    if target.file_name().is_none() {
        return Some("The target needs a file name".to_string());
    }
    if must_stay_in_root {
        let root = normalize(Path::new(root));
        if !target.starts_with(&root) {
            return Some("The template leads outside the organized folder".to_string());
        }
    }
    // Renames stay in the same folder; moves may go elsewhere.
    if let Some(name) = target.file_name().and_then(|name| name.to_str())
        && let Some(problem) = name_problem(name)
    {
        return Some(problem);
    }
    // Every component below the root must be a valid folder name too.
    for component in target.components() {
        if let Component::Normal(part) = component {
            let part = part.to_string_lossy();
            if let Some(problem) = name_problem(&part) {
                return Some(format!("Folder \"{part}\": {problem}"));
            }
        }
    }
    None
}

/// A file or folder name Windows can create.
pub fn name_problem(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some("The name is empty".to_string());
    }
    if name == "." || name == ".." {
        return Some("The name is not a real name".to_string());
    }
    if let Some(character) = name.chars().find(|character| {
        matches!(character, '<' | '>' | ':' | '"' | '|' | '?' | '*') || character.is_control()
    }) {
        return Some(format!("The name contains {character:?}"));
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Some("The name ends with a dot or a space".to_string());
    }
    let stem = name.split('.').next().unwrap_or(name).trim().to_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        return Some(format!("{stem} is a reserved device name"));
    }
    None
}

fn same_path(left: &Path, right: &Path) -> bool {
    left.to_string_lossy()
        .eq_ignore_ascii_case(&right.to_string_lossy())
}

/// Resolve `.` and `..` lexically, without touching the disk.
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_names_pass() {
        assert_eq!(name_problem("holiday-2024.jpg"), None);
        assert_eq!(name_problem("Q3 report.pdf"), None);
    }

    #[test]
    fn windows_landmines_are_refused() {
        assert!(name_problem("what?.txt").is_some());
        assert!(name_problem("a:b.txt").is_some());
        assert!(name_problem("con.txt").is_some());
        assert!(name_problem("LPT1").is_some());
        assert!(name_problem("trailing.").is_some());
        assert!(name_problem("trailing ").is_some());
    }

    #[test]
    fn templates_may_not_escape_the_root() {
        let root = r"C:\Photos";
        let source = r"C:\Photos\a.jpg";
        assert!(target_problem(root, source, Path::new(r"C:\Photos\2024\a.jpg"), true).is_none());
        assert!(
            target_problem(root, source, Path::new(r"C:\Photos\..\Windows\a.jpg"), true).is_some()
        );
        // An explicit move destination may live anywhere.
        assert!(target_problem(root, source, Path::new(r"D:\Archive\a.jpg"), false).is_none());
    }

    #[test]
    fn the_source_itself_is_not_a_target() {
        let problem = target_problem(
            r"C:\Work",
            r"C:\Work\a.txt",
            Path::new(r"c:\work\A.txt"),
            false,
        );
        assert!(problem.is_some());
    }
}
