//! Sidecar subtitles: `.srt`, `.vtt`, `.ass` / `.ssa`. Pure Rust parsing and
//! lookup next to the media file, so the player can draw the right line.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct SubtitleCue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

impl SubtitleCue {
    pub fn matches(&self, position_ms: u64) -> bool {
        position_ms >= self.start_ms && position_ms < self.end_ms
    }
}

/// The subtitle line at `position_ms`, if any.
pub fn cue_at(cues: &[SubtitleCue], position_ms: u64) -> Option<&str> {
    cues.iter()
        .find(|cue| cue.matches(position_ms))
        .map(|cue| cue.text.as_str())
}

/// Subtitle files next to a media file, best match first: the same stem
/// (`movie.srt`), then a language suffix (`movie.en.srt`, `movie.tr.srt`).
pub fn find_sidecar(media: &Path) -> Option<PathBuf> {
    const EXTENSIONS: [&str; 4] = ["srt", "vtt", "ass", "ssa"];
    let parent = media.parent()?;
    let stem = media.file_stem()?.to_string_lossy().to_string();
    let stem_lower = stem.to_lowercase();
    for extension in EXTENSIONS {
        let exact = parent.join(format!("{stem}.{extension}"));
        if exact.is_file() {
            return Some(exact);
        }
    }
    let mut best: Option<PathBuf> = None;
    let entries = std::fs::read_dir(parent).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(extension) = path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        if !EXTENSIONS
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(extension))
        {
            continue;
        }
        let Some(name_stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let name_lower = name_stem.to_lowercase();
        if name_lower
            .strip_prefix(&stem_lower)
            .is_some_and(|rest| rest.starts_with('.'))
            && best.is_none()
        {
            best = Some(path);
        }
    }
    best
}

/// Read and parse a subtitle file by its extension (SRT when unknown).
pub fn load_subtitles(path: &Path) -> Vec<SubtitleCue> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}');
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("srt")
        .to_ascii_lowercase();
    match extension.as_str() {
        "vtt" => parse_vtt(text),
        "ass" | "ssa" => parse_ass(text),
        _ => parse_srt(text),
    }
}

fn parse_clock(text: &str) -> Option<u64> {
    let text = text.trim().replace(',', ".");
    let (main, fraction) = match text.split_once('.') {
        Some((main, fraction)) => (main, fraction),
        None => (text.as_str(), ""),
    };
    let parts: Vec<&str> = main.split(':').collect();
    let (hours, minutes, seconds) = match parts.as_slice() {
        [h, m, s] => (
            h.parse::<u64>().ok()?,
            m.parse::<u64>().ok()?,
            s.parse::<u64>().ok()?,
        ),
        [m, s] => (0, m.parse::<u64>().ok()?, s.parse::<u64>().ok()?),
        _ => return None,
    };
    let mut millis = 0u64;
    if !fraction.is_empty() {
        let digits: String = fraction.chars().take(3).collect();
        let value = digits.parse::<u64>().ok()?;
        millis = match digits.len() {
            1 => value * 100,
            2 => value * 10,
            _ => value,
        };
    }
    Some(((hours * 60 + minutes) * 60 + seconds) * 1000 + millis)
}

fn clean_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '<' {
            for next in chars.by_ref() {
                if next == '>' {
                    break;
                }
            }
            continue;
        }
        if ch == '{' {
            // ASS override block: {\i1} and friends
            for next in chars.by_ref() {
                if next == '}' {
                    break;
                }
            }
            continue;
        }
        out.push(ch);
    }
    out.trim().to_string()
}

/// SubRip (`.srt`): numbered blocks with `start --> end` timestamps.
pub fn parse_srt(text: &str) -> Vec<SubtitleCue> {
    let mut cues = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index].trim();
        if line.is_empty() {
            index += 1;
            continue;
        }
        // A cue may start with an index line or straight with the timing.
        let (timing_line, timing_index) = if line.contains("-->") {
            (line, index)
        } else {
            match lines.get(index + 1) {
                Some(next) if next.contains("-->") => (next.trim(), index + 1),
                _ => {
                    index += 1;
                    continue;
                }
            }
        };
        let Some((start_text, rest)) = timing_line.split_once("-->") else {
            index += 1;
            continue;
        };
        let end_text = rest.trim().split_whitespace().next().unwrap_or("");
        let (Some(start_ms), Some(end_ms)) = (parse_clock(start_text), parse_clock(end_text))
        else {
            index = timing_index + 1;
            continue;
        };
        let mut text_lines = Vec::new();
        let mut cursor = timing_index + 1;
        while cursor < lines.len() {
            let next = lines[cursor].trim();
            if next.is_empty() {
                break;
            }
            if next.contains("-->") {
                break;
            }
            text_lines.push(clean_text(lines[cursor]));
            cursor += 1;
        }
        if end_ms >= start_ms && !text_lines.is_empty() {
            cues.push(SubtitleCue {
                start_ms,
                end_ms,
                text: text_lines.join("\n"),
            });
        }
        index = cursor.max(timing_index + 1);
    }
    cues
}

/// WebVTT (`.vtt`), the same timestamps as SRT with dots.
pub fn parse_vtt(text: &str) -> Vec<SubtitleCue> {
    let mut cues = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index].trim();
        if !line.contains("-->") {
            index += 1;
            continue;
        }
        let Some((start_text, rest)) = line.split_once("-->") else {
            index += 1;
            continue;
        };
        let end_text = rest.trim().split_whitespace().next().unwrap_or("");
        let (Some(start_ms), Some(end_ms)) = (parse_clock(start_text), parse_clock(end_text))
        else {
            index += 1;
            continue;
        };
        let mut text_lines = Vec::new();
        let mut cursor = index + 1;
        while cursor < lines.len() {
            let next = lines[cursor].trim();
            if next.is_empty() {
                break;
            }
            if next.contains("-->") {
                break;
            }
            text_lines.push(clean_text(lines[cursor]));
            cursor += 1;
        }
        if end_ms >= start_ms && !text_lines.is_empty() {
            cues.push(SubtitleCue {
                start_ms,
                end_ms,
                text: text_lines.join("\n"),
            });
        }
        index = cursor.max(index + 1);
    }
    cues
}

/// Advanced SubStation Alpha (`.ass` / `.ssa`): `Dialogue:` lines in `[Events]`.
pub fn parse_ass(text: &str) -> Vec<SubtitleCue> {
    let mut cues = Vec::new();
    let mut fields: Vec<String> = vec![
        "layer".into(),
        "start".into(),
        "end".into(),
        "style".into(),
        "name".into(),
        "marginl".into(),
        "marginr".into(),
        "marginv".into(),
        "effect".into(),
        "text".into(),
    ];
    let mut in_events = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_events = trimmed.eq_ignore_ascii_case("[events]");
            continue;
        }
        if !in_events {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("Format:") {
            fields = rest
                .split(',')
                .map(|field| field.trim().to_ascii_lowercase())
                .collect();
            continue;
        }
        let Some(rest) = trimmed.strip_prefix("Dialogue:") else {
            continue;
        };
        let columns: Vec<&str> = rest.splitn(fields.len(), ',').collect();
        let value = |name: &str| -> Option<&str> {
            let index = fields
                .iter()
                .position(|field| field.eq_ignore_ascii_case(name))?;
            columns.get(index).copied()
        };
        let (Some(start), Some(end)) = (value("start"), value("end")) else {
            continue;
        };
        let (Some(start_ms), Some(end_ms)) = (parse_clock(start.trim()), parse_clock(end.trim()))
        else {
            continue;
        };
        let text = value("text")
            .unwrap_or("")
            .replace("\\N", "\n")
            .replace("\\n", "\n")
            .replace("\\h", " ");
        let text = clean_text(&text);
        if end_ms >= start_ms && !text.is_empty() {
            cues.push(SubtitleCue {
                start_ms,
                end_ms,
                text,
            });
        }
    }
    cues
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srt_parses_cues_and_finds_the_active_line() {
        let srt = "1\n00:00:01,000 --> 00:00:04,500\nHello <i>there</i>\n\n2\n00:00:05,000 --> 00:00:06,000\nSecond line\nkeeps going\n";
        let cues = parse_srt(srt);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].start_ms, 1000);
        assert_eq!(cues[0].end_ms, 4500);
        assert_eq!(cues[0].text, "Hello there");
        assert_eq!(cue_at(&cues, 2000), Some("Hello there"));
        assert_eq!(cue_at(&cues, 4800), None);
        assert_eq!(cue_at(&cues, 5500), Some("Second line\nkeeps going"));
    }

    #[test]
    fn vtt_accepts_header_and_dotted_times() {
        let vtt = "WEBVTT\n\n00:00.500 --> 00:02.000 align:start\nFirst\n\n00:00:02.000 --> 00:00:03.000\nSecond\n";
        let cues = parse_vtt(vtt);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].start_ms, 500);
        assert_eq!(cues[0].text, "First");
        assert_eq!(cues[1].end_ms, 3000);
    }

    #[test]
    fn ass_reads_dialogue_lines_and_strips_overrides() {
        let ass = "[Script Info]\nTitle: x\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.20,0:00:03.40,Default,,0,0,0,,{\\an8}Hi\\Nthere\n";
        let cues = parse_ass(ass);
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].start_ms, 1200);
        assert_eq!(cues[0].end_ms, 3400);
        assert_eq!(cues[0].text, "Hi\nthere");
    }

    #[test]
    fn sidecar_lookup_prefers_exact_and_falls_back_to_language_suffix() {
        let dir = std::env::temp_dir().join(format!("dfe-subs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let movie = dir.join("movie.mkv");
        std::fs::write(&movie, b"x").unwrap();
        assert_eq!(find_sidecar(&movie), None);
        std::fs::write(dir.join("movie.en.srt"), b"").unwrap();
        assert_eq!(find_sidecar(&movie), Some(dir.join("movie.en.srt")));
        std::fs::write(dir.join("movie.srt"), b"").unwrap();
        assert_eq!(find_sidecar(&movie), Some(dir.join("movie.srt")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
