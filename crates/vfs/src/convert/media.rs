//! Audio and video conversions through `ffmpeg` when it is installed.
//!
//! ffmpeg runs as a helper process: cancelling kills it, a timeout kills it,
//! and the caller removes the partial file.

use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// No single file may hang the job forever.
const TIMEOUT: Duration = Duration::from_secs(600);

pub fn ffmpeg_available() -> bool {
    crate::hidden_command("ffmpeg")
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// The ffmpeg arguments for a target, or `None` when the target is not media.
fn codec_args(target_ext: &str) -> Option<Vec<&'static str>> {
    Some(match target_ext {
        "wav" => vec!["-vn", "-c:a", "pcm_s16le"],
        "mp3" => vec!["-vn", "-c:a", "libmp3lame", "-q:a", "2"],
        "flac" => vec!["-vn", "-c:a", "flac"],
        "ogg" => vec!["-vn", "-c:a", "libvorbis", "-q:a", "5"],
        "opus" => vec!["-vn", "-c:a", "libopus", "-b:a", "160k"],
        "aac" => vec!["-vn", "-c:a", "aac", "-b:a", "192k"],
        "mp4" => vec![
            "-c:v",
            "libx264",
            "-preset",
            "medium",
            "-crf",
            "20",
            "-c:a",
            "aac",
            "-movflags",
            "+faststart",
        ],
        "webm" => vec![
            "-c:v",
            "libvpx-vp9",
            "-crf",
            "32",
            "-b:v",
            "0",
            "-c:a",
            "libopus",
        ],
        "gif" => vec!["-vf", "fps=12,scale=480:-1:flags=lanczos", "-loop", "0"],
        "png" => vec!["-frames:v", "1"],
        _ => return None,
    })
}

pub fn convert(
    source: &Path,
    target: &Path,
    target_ext: &str,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let Some(codec) = codec_args(target_ext) else {
        return Err(format!("Unsupported media format: {target_ext}"));
    };
    if !ffmpeg_available() {
        return Err("ffmpeg is not installed - audio and video need it on PATH".to_string());
    }
    let mut child = crate::hidden_command("ffmpeg")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-y")
        .arg("-i")
        .arg(source)
        .args(&codec)
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("ffmpeg could not start: {error}"))?;
    let started = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Cancelled".to_string());
        }
        if started.elapsed() > TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err("ffmpeg timed out".to_string());
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => {
                let mut message = String::new();
                if let Some(mut stderr) = child.stderr.take() {
                    use std::io::Read;
                    let _ = stderr.read_to_string(&mut message);
                }
                let message = message.trim();
                return Err(if message.is_empty() {
                    format!("ffmpeg failed ({status})")
                } else {
                    format!("ffmpeg: {message}")
                });
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(120)),
            Err(error) => return Err(format!("ffmpeg could not be watched: {error}")),
        }
    }
}
