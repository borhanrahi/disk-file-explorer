//! Convert files to another format, next to the original.
//!
//! Pictures, tables, documents and archives convert in-process; audio and
//! video go through `ffmpeg` when it is installed. Every conversion writes a
//! fresh numbered file and never overwrites: the work happens in a `.part`
//! file that is renamed only on success, so a cancel or a crash leaves no
//! half-written output.

pub mod archive;
pub mod document;
pub mod media;
pub mod picture;
pub mod table;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// The family a conversion belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConvertFamily {
    Picture,
    Audio,
    Video,
    Document,
    Table,
    Archive,
}

impl ConvertFamily {
    pub fn key(self) -> &'static str {
        match self {
            ConvertFamily::Picture => "picture",
            ConvertFamily::Audio => "audio",
            ConvertFamily::Video => "video",
            ConvertFamily::Document => "document",
            ConvertFamily::Table => "table",
            ConvertFamily::Archive => "archive",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ConvertFamily::Picture => "Picture",
            ConvertFamily::Audio => "Audio",
            ConvertFamily::Video => "Video",
            ConvertFamily::Document => "Document",
            ConvertFamily::Table => "Table",
            ConvertFamily::Archive => "Archive",
        }
    }
}

/// One format the user can pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetFormat {
    pub family: ConvertFamily,
    pub ext: &'static str,
    pub label: &'static str,
}

const fn target(family: ConvertFamily, ext: &'static str, label: &'static str) -> TargetFormat {
    TargetFormat { family, ext, label }
}

pub const PICTURE_TARGETS: [TargetFormat; 6] = [
    target(ConvertFamily::Picture, "png", "PNG"),
    target(ConvertFamily::Picture, "jpg", "JPEG"),
    target(ConvertFamily::Picture, "webp", "WebP"),
    target(ConvertFamily::Picture, "bmp", "BMP"),
    target(ConvertFamily::Picture, "gif", "GIF"),
    target(ConvertFamily::Picture, "ico", "ICO"),
];

pub const TABLE_TARGETS: [TargetFormat; 5] = [
    target(ConvertFamily::Table, "csv", "CSV"),
    target(ConvertFamily::Table, "tsv", "TSV"),
    target(ConvertFamily::Table, "json", "JSON"),
    target(ConvertFamily::Table, "html", "HTML table"),
    target(ConvertFamily::Table, "md", "Markdown"),
];

pub const DOCUMENT_TARGETS: [TargetFormat; 5] = [
    target(ConvertFamily::Document, "txt", "Text"),
    target(ConvertFamily::Document, "md", "Markdown"),
    target(ConvertFamily::Document, "html", "HTML"),
    target(ConvertFamily::Document, "pdf", "PDF"),
    target(ConvertFamily::Document, "docx", "Word"),
];

pub const ARCHIVE_TARGETS: [TargetFormat; 4] = [
    target(ConvertFamily::Archive, "zip", "ZIP"),
    target(ConvertFamily::Archive, "7z", "7z"),
    target(ConvertFamily::Archive, "tar.gz", "tar.gz"),
    target(ConvertFamily::Archive, "tar.zst", "tar.zst"),
];

pub const AUDIO_TARGETS: [TargetFormat; 6] = [
    target(ConvertFamily::Audio, "wav", "WAV"),
    target(ConvertFamily::Audio, "mp3", "MP3"),
    target(ConvertFamily::Audio, "flac", "FLAC"),
    target(ConvertFamily::Audio, "ogg", "OGG"),
    target(ConvertFamily::Audio, "opus", "Opus"),
    target(ConvertFamily::Audio, "aac", "AAC"),
];

pub const VIDEO_TARGETS: [TargetFormat; 5] = [
    target(ConvertFamily::Video, "mp4", "MP4"),
    target(ConvertFamily::Video, "webm", "WebM"),
    target(ConvertFamily::Video, "gif", "GIF"),
    target(ConvertFamily::Video, "mp3", "Audio only"),
    target(ConvertFamily::Video, "png", "First frame"),
];

const PICTURE_EXTENSIONS: [&str; 10] = [
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "avif", "tif", "tiff",
];
const AUDIO_EXTENSIONS: [&str; 10] = [
    "mp3", "wav", "flac", "ogg", "opus", "aac", "m4a", "aiff", "aif", "wma",
];
const VIDEO_EXTENSIONS: [&str; 10] = [
    "mp4", "mkv", "mov", "avi", "webm", "wmv", "m4v", "flv", "mpeg", "mpg",
];
const DOCUMENT_EXTENSIONS: [&str; 7] = ["txt", "md", "markdown", "html", "htm", "pdf", "docx"];
const TABLE_EXTENSIONS: [&str; 6] = ["csv", "tsv", "json", "html", "htm", "md"];
const ARCHIVE_EXTENSIONS: [&str; 11] = [
    "zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "iso", "zst", "tar.gz",
];

pub fn extension_of(path: &str) -> String {
    Path::new(path)
        .extension()
        .map(|extension| extension.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn in_list(extension: &str, list: &[&str]) -> bool {
    list.iter().any(|item| *item == extension)
}

/// Every family this file could be converted as (html can be a document or a
/// table, for example).
pub fn families_of(path: &str) -> Vec<ConvertFamily> {
    let extension = extension_of(path);
    let mut families = Vec::new();
    if in_list(&extension, &DOCUMENT_EXTENSIONS) {
        families.push(ConvertFamily::Document);
    }
    if in_list(&extension, &TABLE_EXTENSIONS) && extension != "md" {
        families.push(ConvertFamily::Table);
    }
    if in_list(&extension, &PICTURE_EXTENSIONS) {
        families.push(ConvertFamily::Picture);
    }
    if in_list(&extension, &ARCHIVE_EXTENSIONS) {
        families.push(ConvertFamily::Archive);
    }
    if in_list(&extension, &AUDIO_EXTENSIONS) {
        families.push(ConvertFamily::Audio);
    }
    if in_list(&extension, &VIDEO_EXTENSIONS) {
        families.push(ConvertFamily::Video);
    }
    families
}

pub fn family_of(path: &str) -> Option<ConvertFamily> {
    families_of(path).into_iter().next()
}

/// The formats offered for a file, one entry per extension.
pub fn targets_for(path: &str) -> Vec<TargetFormat> {
    let extension = extension_of(path);
    let mut targets: Vec<TargetFormat> = Vec::new();
    let mut push = |candidate: TargetFormat| {
        if !targets.iter().any(|existing| existing.ext == candidate.ext) {
            targets.push(candidate);
        }
    };
    for family in families_of(path) {
        match family {
            ConvertFamily::Picture => {
                for candidate in PICTURE_TARGETS {
                    push(candidate);
                }
                push(target(ConvertFamily::Document, "pdf", "PDF"));
            }
            ConvertFamily::Audio => {
                for candidate in AUDIO_TARGETS {
                    push(candidate);
                }
            }
            ConvertFamily::Video => {
                for candidate in VIDEO_TARGETS {
                    push(candidate);
                }
            }
            ConvertFamily::Document => {
                if extension == "pdf" {
                    push(target(ConvertFamily::Document, "png", "PNG page"));
                } else if extension == "docx" {
                    for candidate in [
                        target(ConvertFamily::Document, "txt", "Text"),
                        target(ConvertFamily::Document, "md", "Markdown"),
                        target(ConvertFamily::Document, "pdf", "PDF"),
                        target(ConvertFamily::Document, "html", "HTML"),
                    ] {
                        push(candidate);
                    }
                } else {
                    for candidate in DOCUMENT_TARGETS {
                        push(candidate);
                    }
                }
            }
            ConvertFamily::Table => {
                for candidate in TABLE_TARGETS {
                    push(candidate);
                }
            }
            ConvertFamily::Archive => {
                for candidate in ARCHIVE_TARGETS {
                    push(candidate);
                }
            }
        }
    }
    targets.retain(|candidate| candidate.ext != extension);
    targets
}

/// A free `name (n).ext` next to the original. Never an existing file.
pub fn numbered_target(source: &Path, extension: &str) -> PathBuf {
    let parent = source.parent().unwrap_or_else(|| Path::new(""));
    let stem = source
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_else(|| "converted".to_string());
    for index in 0..10_000 {
        let name = if index == 0 {
            format!("{stem}.{extension}")
        } else {
            format!("{stem} ({index}).{extension}")
        };
        let candidate = parent.join(name);
        let part = partial_path(&candidate);
        if !candidate.exists() && !part.exists() {
            return candidate;
        }
    }
    parent.join(format!("{stem} (converted).{extension}"))
}

/// The temporary name a conversion writes before it is renamed into place.
fn partial_path(target: &Path) -> PathBuf {
    let stem = target
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_default();
    let extension = target
        .extension()
        .map(|extension| extension.to_string_lossy().to_string())
        .unwrap_or_default();
    target.with_file_name(format!("{stem}.part.{extension}"))
}

/// One file's result.
#[derive(Debug, Clone)]
pub struct ConvertOutcome {
    pub source: String,
    pub target: Option<String>,
    pub error: Option<String>,
}

impl ConvertOutcome {
    pub fn ok(&self) -> bool {
        self.error.is_none()
    }
}

/// Convert one file. The returned path is the finished file.
pub fn convert_one(
    source: &Path,
    format: TargetFormat,
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    if !source.is_file() {
        return Err("Not a file".to_string());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled".to_string());
    }
    let target = numbered_target(source, format.ext);
    let partial = partial_path(&target);
    let _ = std::fs::remove_file(&partial);
    let result = match format.family {
        ConvertFamily::Picture => picture::convert(source, &partial),
        ConvertFamily::Document => document::convert(source, &partial, format.ext),
        ConvertFamily::Table => table::convert(source, &partial),
        ConvertFamily::Archive => archive::convert(source, &partial, format.ext),
        ConvertFamily::Audio | ConvertFamily::Video => {
            media::convert(source, &partial, format.ext, cancel)
        }
    };
    match result {
        Ok(()) => match std::fs::rename(&partial, &target) {
            Ok(()) => Ok(target),
            Err(error) => {
                let _ = std::fs::remove_file(&partial);
                Err(format!("Could not finish the file: {error}"))
            }
        },
        Err(error) => {
            let _ = std::fs::remove_file(&partial);
            Err(error)
        }
    }
}

/// Convert a list, one file at a time. Cancelling stops after the current file.
pub fn convert_many(
    files: &[String],
    format: TargetFormat,
    cancel: &AtomicBool,
    mut progress: impl FnMut(usize, usize),
) -> Vec<ConvertOutcome> {
    let total = files.len();
    let mut outcomes = Vec::with_capacity(total);
    for (index, file) in files.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            outcomes.push(ConvertOutcome {
                source: file.clone(),
                target: None,
                error: Some("Cancelled".to_string()),
            });
            continue;
        }
        progress(index, total);
        let outcome = match convert_one(Path::new(file), format, cancel) {
            Ok(target) => ConvertOutcome {
                source: file.clone(),
                target: Some(target.to_string_lossy().to_string()),
                error: None,
            },
            Err(error) => ConvertOutcome {
                source: file.clone(),
                target: None,
                error: Some(error),
            },
        };
        outcomes.push(outcome);
    }
    progress(total, total);
    outcomes
}

pub fn ffmpeg_available() -> bool {
    media::ffmpeg_available()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_depend_on_the_extension() {
        let picture = targets_for("photo.png");
        assert!(picture.iter().any(|target| target.ext == "jpg"));
        assert!(picture.iter().any(|target| target.ext == "pdf"));
        assert!(!picture.iter().any(|target| target.ext == "png"));

        let csv = targets_for("data.csv");
        assert!(csv.iter().any(|target| target.ext == "json"));
        assert!(!csv.iter().any(|target| target.ext == "pdf"));

        let video = targets_for("clip.mp4");
        assert!(video.iter().any(|target| target.ext == "gif"));
        assert!(video.iter().any(|target| target.ext == "mp3"));
    }

    #[test]
    fn numbered_targets_never_hit_an_existing_file() {
        let dir = std::env::temp_dir().join(format!("dfe-convert-name-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("a.png");
        std::fs::write(&source, b"x").unwrap();
        let first = numbered_target(&source, "jpg");
        assert_eq!(first.file_name().unwrap(), "a.jpg");
        std::fs::write(&first, b"x").unwrap();
        let second = numbered_target(&source, "jpg");
        assert_eq!(second.file_name().unwrap(), "a (1).jpg");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
