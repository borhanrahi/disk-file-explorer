//! Repack an archive into another archive format: extract to a scratch
//! folder, then write ZIP, 7z, tar, tar.gz or tar.zst.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

pub fn convert(source: &Path, target: &Path, target_ext: &str) -> Result<(), String> {
    let scratch = scratch_dir();
    let _ = std::fs::remove_dir_all(&scratch);
    let extracted = crate::archive::extract_archive(&source.to_string_lossy(), &scratch);
    let result = extracted.and_then(|_| match target_ext {
        "zip" => write_zip(&scratch, target),
        "7z" => write_7z(&scratch, target),
        "tar" => write_tar_plain(&scratch, target),
        "tar.gz" | "tgz" => write_tar_gz(&scratch, target),
        "tar.zst" | "tzst" => write_tar_zst(&scratch, target),
        other => Err(format!("Unsupported archive format: {other}")),
    });
    let _ = std::fs::remove_dir_all(&scratch);
    result
}

fn scratch_dir() -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("dfe-convert-{}-{stamp}", std::process::id()))
}

/// Every file below `root`, with the path relative to it, sorted.
fn walk_files(root: &Path) -> Result<Vec<(PathBuf, String)>, String> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|error| error.to_string())?;
        for entry in entries {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            let file_type = entry.file_type().map_err(|error| error.to_string())?;
            if file_type.is_dir() {
                stack.push(path);
            } else if file_type.is_file() {
                let relative = path
                    .strip_prefix(root)
                    .map_err(|_| "The extracted file escaped the scratch folder".to_string())?
                    .to_string_lossy()
                    .replace('\\', "/");
                files.push((path, relative));
            }
        }
    }
    files.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(files)
}

fn write_zip(root: &Path, target: &Path) -> Result<(), String> {
    let file = File::create(target).map_err(|error| error.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (path, name) in walk_files(root)? {
        zip.start_file(name, options)
            .map_err(|error| error.to_string())?;
        let mut input = File::open(&path).map_err(|error| error.to_string())?;
        std::io::copy(&mut input, &mut zip).map_err(|error| error.to_string())?;
    }
    zip.finish().map_err(|error| error.to_string())?;
    Ok(())
}

fn write_7z(root: &Path, target: &Path) -> Result<(), String> {
    let mut writer =
        sevenz_rust2::ArchiveWriter::create(target).map_err(|error| error.to_string())?;
    for (path, name) in walk_files(root)? {
        let entry = sevenz_rust2::ArchiveEntry::from_path(&path, name);
        let input = File::open(&path).map_err(|error| error.to_string())?;
        writer
            .push_archive_entry(entry, Some(input))
            .map_err(|error| error.to_string())?;
    }
    writer.finish().map_err(|error| error.to_string())?;
    Ok(())
}

fn write_tar<W: Write>(writer: W, root: &Path) -> Result<W, String> {
    let mut builder = tar::Builder::new(writer);
    for (path, name) in walk_files(root)? {
        builder
            .append_path_with_name(&path, &name)
            .map_err(|error| error.to_string())?;
    }
    builder.into_inner().map_err(|error| error.to_string())
}

fn write_tar_plain(root: &Path, target: &Path) -> Result<(), String> {
    let file = File::create(target).map_err(|error| error.to_string())?;
    let mut file = write_tar(file, root)?;
    file.flush().map_err(|error| error.to_string())?;
    Ok(())
}

fn write_tar_gz(root: &Path, target: &Path) -> Result<(), String> {
    let file = File::create(target).map_err(|error| error.to_string())?;
    let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
    let encoder = write_tar(encoder, root)?;
    let mut file = encoder.finish().map_err(|error| error.to_string())?;
    file.flush().map_err(|error| error.to_string())?;
    Ok(())
}

fn write_tar_zst(root: &Path, target: &Path) -> Result<(), String> {
    let file = File::create(target).map_err(|error| error.to_string())?;
    let encoder = zstd::stream::write::Encoder::new(file, 3).map_err(|error| error.to_string())?;
    let encoder = write_tar(encoder, root)?;
    let mut file = encoder.finish().map_err(|error| error.to_string())?;
    file.flush().map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip_to_tar_gz_and_back() {
        let scratch = scratch_dir();
        let _ = std::fs::remove_dir_all(&scratch);
        let content = scratch.join("content");
        let output = scratch.join("output");
        std::fs::create_dir_all(content.join("inner")).unwrap();
        std::fs::create_dir_all(&output).unwrap();
        std::fs::write(content.join("a.txt"), b"hello").unwrap();
        std::fs::write(content.join("inner").join("b.txt"), b"world").unwrap();
        let zip = output.join("source.zip");
        write_zip(&content, &zip).unwrap();
        let tar = output.join("out.tar.gz");
        convert(&zip, &tar, "tar.gz").unwrap();
        let back = output.join("back.zip");
        convert(&tar, &back, "zip").unwrap();
        let file = File::open(&back).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        assert_eq!(archive.len(), 2);
        let mut text = String::new();
        std::io::Read::read_to_string(&mut archive.by_name("inner/b.txt").unwrap(), &mut text)
            .unwrap();
        assert_eq!(text, "world");
        let _ = std::fs::remove_dir_all(&scratch);
    }
}
