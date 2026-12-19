//! Media helpers: extension lists, waveform peaks for the scrubber, and the
//! Windows Media Foundation audio decoder used for non-WAV files.

use std::path::Path;

pub const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "wav", "flac", "aac", "m4a", "ogg", "oga", "opus", "wma", "aif", "aiff", "ac3",
    "mka", "mid", "midi",
];

pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mov", "wmv", "avi", "mkv", "webm", "flv", "mpg", "mpeg", "3gp", "ts",
    "mts", "m2ts", "ogv", "vob", "asf", "rm", "rmvb",
];

pub fn is_audio_extension(extension: &str) -> bool {
    AUDIO_EXTENSIONS
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(extension))
}

pub fn is_video_extension(extension: &str) -> bool {
    VIDEO_EXTENSIONS
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(extension))
}

pub fn is_media_extension(extension: &str) -> bool {
    is_audio_extension(extension) || is_video_extension(extension)
}

/// A path-aware check: `.ts` is both TypeScript source and MPEG transport
/// stream, so only treat it as video when the bytes look like muxed TS packets.
pub fn is_video_file(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|ext| ext.to_str()) else {
        return false;
    };
    if !is_video_extension(extension) {
        return false;
    }
    if extension.eq_ignore_ascii_case("ts") {
        return is_mpeg_transport_stream(path);
    }
    true
}

/// True for audio and video files only (never TypeScript `.ts` sources).
pub fn is_media_file(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|ext| ext.to_str()) else {
        return false;
    };
    is_audio_extension(extension) || is_video_file(path)
}

fn is_mpeg_transport_stream(path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut probe = [0u8; 377];
    let Ok(read) = file.read(&mut probe) else {
        return false;
    };
    read >= 189 && probe[0] == 0x47 && probe[188] == 0x47
}

/// Loudness of a track along its length: `bars` values in 0..1, the loudest 1.
/// WAV is read directly; every other format is decoded to PCM through Media
/// Foundation on Windows. `None` when the file has no readable audio.
pub fn waveform(path: &Path, bars: usize) -> Option<Vec<f32>> {
    if bars == 0 {
        return None;
    }
    if let Some(peaks) = wav_waveform(path, bars) {
        return Some(peaks);
    }
    #[cfg(windows)]
    {
        mf_waveform(path, bars)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn normalize(peaks: Vec<f32>) -> Option<Vec<f32>> {
    let max = peaks.iter().copied().fold(0.0f32, f32::max);
    if max <= 0.0 {
        return None;
    }
    Some(
        peaks
            .into_iter()
            .map(|value| (value / max).powf(0.8))
            .collect(),
    )
}

// --- WAV --------------------------------------------------------------------

struct WavInfo {
    data_offset: u64,
    data_len: u64,
    channels: u16,
    sample_rate: u32,
    bits: u16,
    float: bool,
}

fn read_wav_info(file: &mut std::fs::File) -> Option<WavInfo> {
    use std::io::{Read, Seek, SeekFrom};
    let file_len = file.metadata().ok()?.len();
    let mut header = [0u8; 12];
    file.read_exact(&mut header).ok()?;
    if &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        return None;
    }
    let mut position = 12u64;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits = 0u16;
    let mut float = false;
    let mut data_offset = 0u64;
    let mut data_len = 0u64;
    while position + 8 <= file_len {
        file.seek(SeekFrom::Start(position)).ok()?;
        let mut chunk = [0u8; 8];
        file.read_exact(&mut chunk).ok()?;
        let size = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]) as u64;
        let body = position + 8;
        if &chunk[0..4] == b"fmt " && size >= 16 {
            let mut fmt = [0u8; 16];
            file.read_exact(&mut fmt).ok()?;
            let format = u16::from_le_bytes([fmt[0], fmt[1]]);
            channels = u16::from_le_bytes([fmt[2], fmt[3]]);
            sample_rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
            bits = u16::from_le_bytes([fmt[14], fmt[15]]);
            float = format == 3 || (format == 0xFFFE && size >= 26);
            if format == 0xFFFE {
                // WAVE_FORMAT_EXTENSIBLE: the real format is the first two bytes of the GUID.
                let mut extension = [0u8; 8];
                file.seek(SeekFrom::Start(body + 24)).ok()?;
                if file.read_exact(&mut extension).is_ok() {
                    float = u16::from_le_bytes([extension[0], extension[1]]) == 3;
                }
            }
        } else if &chunk[0..4] == b"data" {
            data_offset = body;
            data_len = size.min(file_len.saturating_sub(body));
            break;
        }
        position = body + size + (size & 1);
    }
    if data_offset == 0 || data_len == 0 || channels == 0 || sample_rate == 0 || bits == 0 {
        return None;
    }
    Some(WavInfo {
        data_offset,
        data_len,
        channels,
        sample_rate,
        bits,
        float,
    })
}

fn sample_value(bytes: &[u8], bits: u16, float: bool) -> f32 {
    if float && bits == 32 && bytes.len() >= 4 {
        return f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]).clamp(-1.0, 1.0);
    }
    match bits {
        8 => (bytes[0] as f32 - 128.0) / 128.0,
        16 if bytes.len() >= 2 => {
            i16::from_le_bytes([bytes[0], bytes[1]]) as f32 / 32768.0
        }
        24 if bytes.len() >= 3 => {
            let value = i32::from_le_bytes([0, bytes[0], bytes[1], bytes[2]]) >> 8;
            value as f32 / 8_388_608.0
        }
        32 if bytes.len() >= 4 => {
            i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f32 / 2_147_483_648.0
        }
        _ => 0.0,
    }
}

fn wav_waveform(path: &Path, bars: usize) -> Option<Vec<f32>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let info = read_wav_info(&mut file)?;
    let _ = info.sample_rate;
    let frame_bytes = (u32::from(info.bits) / 8).max(1) as usize * usize::from(info.channels);
    let total_frames = info.data_len / frame_bytes as u64;
    if total_frames == 0 {
        return None;
    }
    let mut peaks = vec![0f32; bars];
    let mut sums = vec![0f32; bars];
    let mut counts = vec![0u64; bars];
    file.seek(SeekFrom::Start(info.data_offset)).ok()?;
    let mut buffer = vec![0u8; 256 * 1024];
    let mut frame_index = 0u64;
    loop {
        let read = file.read(&mut buffer).ok()?;
        if read == 0 {
            break;
        }
        let usable = read - (read % frame_bytes);
        for chunk in buffer[..usable].chunks_exact(frame_bytes) {
            let bucket = ((frame_index * bars as u64) / total_frames) as usize;
            let bucket = bucket.min(bars - 1);
            let mut mono = 0f32;
            let sample_bytes = (u32::from(info.bits) / 8).max(1) as usize;
            for channel in 0..usize::from(info.channels) {
                let start = channel * sample_bytes;
                mono += sample_value(
                    &chunk[start..(start + sample_bytes).min(chunk.len())],
                    info.bits,
                    info.float,
                );
            }
            mono /= f32::from(info.channels);
            sums[bucket] += mono * mono;
            counts[bucket] += 1;
            frame_index += 1;
        }
    }
    for index in 0..bars {
        if counts[index] > 0 {
            peaks[index] = (sums[index] / counts[index] as f32).sqrt();
        }
    }
    normalize(peaks)
}

// --- Media Foundation Source Reader (all other audio formats) ---------------

#[cfg(windows)]
fn mf_waveform(path: &Path, bars: usize) -> Option<Vec<f32>> {
    use windows::core::PCWSTR;
    use windows::Win32::Media::MediaFoundation::{
        IMFAttributes, IMFMediaType, MFAudioFormat_PCM, MFMediaType_Audio, MFCreateMediaType,
        MFCreateSourceReaderFromURL, MFStartup, MFSTARTUP_FULL,
        MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_BLOCK_ALIGNMENT, MF_MT_AUDIO_NUM_CHANNELS,
        MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READERF_ENDOFSTREAM,
        MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_FIRST_AUDIO_STREAM, MF_VERSION,
    };
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

    struct MfGuard;
    static STARTED: std::sync::Once = std::sync::Once::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        STARTED.call_once(|| {
            let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
        });
    }
    let _ = std::marker::PhantomData::<MfGuard>;
    let wide: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let reader = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), None::<&IMFAttributes>).ok()?;
        let all = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
        let audio = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
        reader.SetStreamSelection(all, false).ok()?;
        reader.SetStreamSelection(audio, true).ok()?;
        let media_type: IMFMediaType = MFCreateMediaType().ok()?;
        media_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).ok()?;
        media_type
            .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)
            .ok()?;
        reader
            .SetCurrentMediaType(audio, None, &media_type)
            .ok()?;
        let current = reader.GetCurrentMediaType(audio).ok()?;
        let channels = current
            .GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)
            .unwrap_or(2)
            .max(1) as usize;
        let bits = current
            .GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE)
            .unwrap_or(16)
            .max(8) as u16;
        let block_align = current
            .GetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT)
            .unwrap_or((u32::from(bits) / 8) * channels as u32)
            .max(1) as usize;
        let _ = channels;
        let sample_bytes = (u32::from(bits) / 8).max(1) as usize;
        let frames_per_chunk: Vec<(f32, u64)> = Vec::new();
        let mut chunks = frames_per_chunk;
        let mut frames_seen = 0u64;
        const MAX_FRAMES: u64 = 24_000_000;
        loop {
            let mut flags = 0u32;
            let mut sample: Option<windows::Win32::Media::MediaFoundation::IMFSample> = None;
            if reader
                .ReadSample(
                    audio,
                    0,
                    None,
                    Some(&mut flags),
                    None,
                    Some(&mut sample),
                )
                .is_err()
            {
                break;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
            let Some(sample) = sample else {
                continue;
            };
            let Ok(buffer) = sample.ConvertToContiguousBuffer() else {
                continue;
            };
            let mut pointer: *mut u8 = std::ptr::null_mut();
            let mut length = 0u32;
            if buffer
                .Lock(&mut pointer, None, Some(&mut length))
                .is_err()
            {
                continue;
            }
            let bytes = std::slice::from_raw_parts(pointer, length as usize);
            let frames = bytes.len() / block_align;
            let mut sum = 0f32;
            for frame in 0..frames {
                let base = frame * block_align;
                let mut mono = 0f32;
                for channel in 0..channels {
                    let start = base + channel * sample_bytes;
                    if start + sample_bytes <= bytes.len() {
                        mono += sample_value(&bytes[start..start + sample_bytes], bits, false);
                    }
                }
                mono /= channels as f32;
                sum += mono * mono;
            }
            let _ = buffer.Unlock();
            if frames > 0 {
                chunks.push(((sum / frames as f32).sqrt(), frames as u64));
                frames_seen += frames as u64;
            }
            if frames_seen >= MAX_FRAMES {
                break;
            }
        }
        if chunks.is_empty() {
            return None;
        }
        let mut peaks = vec![0f32; bars];
        let mut weights = vec![0f32; bars];
        let total: u64 = chunks.iter().map(|(_, frames)| *frames).sum();
        let mut cursor = 0u64;
        for (rms, frames) in &chunks {
            let start_bar = ((cursor * bars as u64) / total.max(1)) as usize;
            let end_bar = (((cursor + frames) * bars as u64) / total.max(1)) as usize;
            let end_bar = end_bar.min(bars - 1);
            for bar in start_bar..=end_bar {
                peaks[bar] += rms * *frames as f32;
                weights[bar] += *frames as f32;
            }
            cursor += frames;
        }
        for bar in 0..bars {
            if weights[bar] > 0.0 {
                peaks[bar] /= weights[bar];
            }
        }
        normalize(peaks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_wav(path: &Path, samples: &[i16], rate: u32) {
        use std::io::Write;
        let data_len = (samples.len() * 2) as u32;
        let mut file = std::fs::File::create(path).unwrap();
        file.write_all(b"RIFF").unwrap();
        file.write_all(&(36 + data_len).to_le_bytes()).unwrap();
        file.write_all(b"WAVEfmt ").unwrap();
        file.write_all(&16u32.to_le_bytes()).unwrap();
        file.write_all(&1u16.to_le_bytes()).unwrap();
        file.write_all(&1u16.to_le_bytes()).unwrap();
        file.write_all(&rate.to_le_bytes()).unwrap();
        file.write_all(&(rate * 2).to_le_bytes()).unwrap();
        file.write_all(&2u16.to_le_bytes()).unwrap();
        file.write_all(&16u16.to_le_bytes()).unwrap();
        file.write_all(b"data").unwrap();
        file.write_all(&data_len.to_le_bytes()).unwrap();
        for sample in samples {
            file.write_all(&sample.to_le_bytes()).unwrap();
        }
    }

    #[test]
    fn wav_waveform_follows_loudness() {
        let dir = std::env::temp_dir().join(format!("dfe-wave-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.wav");
        let mut samples = Vec::new();
        // quiet half, loud half
        for index in 0..8000 {
            samples.push(if index < 4000 { 1000 } else { 20000 });
        }
        write_wav(&path, &samples, 8000);
        let peaks = waveform(&path, 8).unwrap();
        assert_eq!(peaks.len(), 8);
        assert!(peaks[0] < 0.2, "{peaks:?}");
        assert!(peaks[7] > 0.8, "{peaks:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn media_extensions_are_recognised() {
        assert!(is_media_extension("MKV"));
        assert!(is_media_extension("mp3"));
        assert!(!is_media_extension("jpg"));
    }

    #[test]
    fn ts_typescript_sources_are_not_media_but_mpeg_ts_is() {
        let dir = std::env::temp_dir().join(format!("dfe-ts-check-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("dataset.ts");
        std::fs::write(&source, "export const rows = [1, 2, 3];\n").unwrap();
        assert!(!is_media_file(&source));
        assert!(!is_video_file(&source));
        let transport = dir.join("clip.ts");
        let mut bytes = vec![0u8; 377];
        bytes[0] = 0x47;
        bytes[188] = 0x47;
        std::fs::write(&transport, &bytes).unwrap();
        assert!(is_media_file(&transport));
        assert!(is_video_file(&transport));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
