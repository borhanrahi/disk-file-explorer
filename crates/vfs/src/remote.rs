//! State shared by the remote providers (FTP and SFTP): the password typed
//! for one connection, trusted server keys, and the question an error carries
//! back to the UI so it can ask and retry.
//!
//! Passwords live in memory only for the life of the process; nothing is
//! written to disk.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// A question the user has to answer before a server can be listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteQuestion {
    /// A password for `target`; `wrong` is true when the one typed was refused.
    Password { target: String, wrong: bool },
    /// A server key that is not in known_hosts yet.
    UnknownKey {
        target: String,
        algorithm: String,
        fingerprint: String,
    },
}

const MARK: &str = "\u{1}remote:";

impl RemoteQuestion {
    pub fn encode(&self) -> String {
        match self {
            RemoteQuestion::Password { target, wrong } => {
                format!("{MARK}pw{}\n{target}", u8::from(*wrong))
            }
            RemoteQuestion::UnknownKey {
                target,
                algorithm,
                fingerprint,
            } => format!("{MARK}key\n{target}\n{algorithm}\n{fingerprint}"),
        }
    }

    /// The question carried in a listing error, when there is one.
    pub fn decode(error: &str) -> Option<RemoteQuestion> {
        let rest = error.rsplit(MARK).next().filter(|_| error.contains(MARK))?;
        let mut lines = rest.split('\n');
        match lines.next()? {
            kind @ ("pw0" | "pw1") => Some(RemoteQuestion::Password {
                target: lines.next()?.to_string(),
                wrong: kind == "pw1",
            }),
            "key" => Some(RemoteQuestion::UnknownKey {
                target: lines.next()?.to_string(),
                algorithm: lines.next()?.to_string(),
                fingerprint: lines.next()?.to_string(),
            }),
            _ => None,
        }
    }
}

/// Wrap a question as the error text a listing returns.
pub fn asked(question: RemoteQuestion) -> String {
    question.encode()
}

fn passwords() -> &'static Mutex<HashMap<String, String>> {
    static PASSWORDS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    PASSWORDS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn set_password(target: &str, password: &str) {
    if let Ok(mut map) = passwords().lock() {
        map.insert(target.to_string(), password.to_string());
    }
}

pub fn password(target: &str) -> Option<String> {
    passwords()
        .lock()
        .ok()
        .and_then(|map| map.get(target).cloned())
}

pub fn clear_password(target: &str) {
    if let Ok(mut map) = passwords().lock() {
        map.remove(target);
    }
}

/// A short stable hash so cached remote downloads never collide.
pub fn short_hash(text: &str) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Where a downloaded remote file waits while it is previewed or opened.
pub fn remote_cache_file(url: &str) -> PathBuf {
    let name = url
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("file")
        .chars()
        .map(|ch| {
            if ch.is_control() || "/\\:*?\"<>|".contains(ch) {
                '_'
            } else {
                ch
            }
        })
        .collect::<String>();
    std::env::temp_dir()
        .join("rustex")
        .join("remote")
        .join(format!("{}-{name}", short_hash(url)))
}

/// True for `ftp://` and `sftp://` locations.
pub fn is_remote_path(path: &str) -> bool {
    crate::ftp::is_ftp_path(path) || crate::sftp::is_sftp_path(path)
}

/// Create a folder named `name` inside a remote folder URL.
pub fn make_dir(parent_url: &str, name: &str) -> Result<(), String> {
    if crate::ftp::is_ftp_path(parent_url) {
        crate::ftp::create_dir_named(parent_url, name)
    } else if crate::sftp::is_sftp_path(parent_url) {
        crate::sftp::make_dir(parent_url, name)
    } else {
        Err("Not a remote folder".to_string())
    }
}

/// Delete one remote file or folder.
pub fn delete_path(url: &str, is_dir: bool) -> Result<(), String> {
    if crate::ftp::is_ftp_path(url) {
        crate::ftp::delete(url, is_dir)
    } else if crate::sftp::is_sftp_path(url) {
        crate::sftp::delete(url, is_dir)
    } else {
        Err("Not a remote path".to_string())
    }
}

/// Rename one remote entry inside its folder.
pub fn rename_path(url: &str, new_name: &str) -> Result<(), String> {
    if crate::ftp::is_ftp_path(url) {
        crate::ftp::rename(url, new_name)
    } else if crate::sftp::is_sftp_path(url) {
        crate::sftp::rename(url, new_name)
    } else {
        Err("Not a remote path".to_string())
    }
}

/// Copy a local file or folder into a remote folder.
pub fn upload_local(local: &std::path::Path, dir_url: &str) -> Result<(), String> {
    if crate::ftp::is_ftp_path(dir_url) {
        crate::ftp::upload_local(local, dir_url)
    } else if crate::sftp::is_sftp_path(dir_url) {
        crate::sftp::upload_local(local, dir_url)
    } else {
        Err("Not a remote folder".to_string())
    }
}

/// A local copy of a remote file (fetched on first use), or the path itself.
pub fn materialize_remote(path: &str) -> Result<PathBuf, String> {
    if crate::ftp::is_ftp_path(path) {
        crate::ftp::download_to_temp(path)
    } else if crate::sftp::is_sftp_path(path) {
        crate::sftp::download_to_temp(path)
    } else {
        Ok(PathBuf::from(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_survive_the_error_text() {
        let asked = RemoteQuestion::Password {
            target: "me@host:21".into(),
            wrong: true,
        };
        assert_eq!(RemoteQuestion::decode(&asked.encode()), Some(asked));
        let key = RemoteQuestion::UnknownKey {
            target: "me@host:22".into(),
            algorithm: "ssh-ed25519".into(),
            fingerprint: "SHA256:abc".into(),
        };
        assert_eq!(RemoteQuestion::decode(&key.encode()), Some(key));
        assert_eq!(RemoteQuestion::decode("plain error"), None);
    }
}
