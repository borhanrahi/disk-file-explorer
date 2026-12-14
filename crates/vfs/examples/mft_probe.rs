//! Dev probe: scan a path and print or write a compact summary.
//!
//! `cargo run -p dfe-vfs --example mft_probe -- C:\ [output.txt]`
//!
//! Run it elevated to exercise the NTFS `$MFT` fast path.

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap_or_else(|| "C:\\".to_string());
    let output = args.next();

    let started = std::time::Instant::now();
    let first_started = std::time::Instant::now();
    let result = dfe_vfs::scan(&path);
    let first_wall = first_started.elapsed();
    let second_started = std::time::Instant::now();
    let warm = dfe_vfs::scan(&path);
    let second_wall = second_started.elapsed();
    let mut text = String::new();
    text.push_str(&format!("path: {path}\n"));
    text.push_str(&format!(
        "source_mft: {}\nfiles: {}\ndirs: {}\ntotal: {}\ntruncated: {}\nskipped: {}\nelapsed: {:?}\nwarm: {:?}\nfirst_wall: {first_wall:?}\nsecond_wall: {second_wall:?}\ncached: {}\n",
        result.source_mft,
        result.files,
        result.dirs,
        result.total,
        result.truncated,
        result.skipped.len(),
        result.elapsed,
        warm.elapsed,
        warm.cached
    ));
    text.push_str(&format!("wall: {:?}\n", started.elapsed()));
    for file in result.largest_files.iter().take(3) {
        text.push_str(&format!("largest: {} {}\n", file.size, file.path));
    }
    for folder in result.skipped.iter().take(5) {
        text.push_str(&format!("skipped: {folder}\n"));
    }

    match output {
        Some(file) => {
            let _ = std::fs::write(file, &text);
        }
        None => print!("{text}"),
    }
}
