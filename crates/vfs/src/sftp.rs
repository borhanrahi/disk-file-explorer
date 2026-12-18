//! SFTP browsing (placeholder while the SSH client is wired in).

use std::path::PathBuf;

pub fn is_sftp_path(path: &str) -> bool {
    path.len() >= 7 && path[..7].eq_ignore_ascii_case("sftp://")
}

pub fn download_to_temp(_url: &str) -> Result<PathBuf, String> {
    Err("SFTP is not available".to_string())
}

pub fn make_dir(_parent_url: &str, _name: &str) -> Result<(), String> {
    Err("SFTP is not available".to_string())
}

pub fn delete(_url: &str, _is_dir: bool) -> Result<(), String> {
    Err("SFTP is not available".to_string())
}

pub fn rename(_url: &str, _new_name: &str) -> Result<(), String> {
    Err("SFTP is not available".to_string())
}

pub fn upload_local(_local: &std::path::Path, _dir_url: &str) -> Result<(), String> {
    Err("SFTP is not available".to_string())
}

pub fn trust_key(_target: &str, _fingerprint: &str) -> Result<(), String> {
    Ok(())
}
