//! SFTP browsing: `sftp://[user@]host[:port]/path` opens like a folder.
//!
//! Signing in tries the user's keys in `~/.ssh` (no passphrase) and then a
//! password the UI supplies for this session ([`crate::remote::set_password`]).
//! The server's key is checked against `~/.ssh/known_hosts`; a new key stops
//! the connection and asks the user, a changed one is refused. One connection
//! is kept per `user@host:port`, and every wait has a timeout so a silent
//! server fails its own listing only.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use dfe_core::{DirListing, EntryInfo, EntryKind};
use russh::client::{self};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate};
use russh_sftp::client::SftpSession;

use crate::remote::{self, RemoteQuestion};
use crate::{VfsError, VfsProvider};

/// How long connecting and signing in may take.
const CONNECT_FOR: Duration = Duration::from_secs(15);
/// How long one request to the server may wait once connected.
const ASK_FOR_SECS: u64 = 20;
/// Key files tried from `~/.ssh`, in OpenSSH's order.
const KEY_FILES: [&str; 3] = ["id_ed25519", "id_ecdsa", "id_rsa"];

/// True for `sftp://` addresses.
pub fn is_sftp_path(path: &str) -> bool {
    path.len() >= 7 && path[..7].eq_ignore_ascii_case("sftp://")
}

/// A parsed SFTP address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SftpUrl {
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
    /// `user@host[:port]` as typed, for rebuilding URLs.
    pub authority: String,
    /// Always starts with `/`, no trailing `/` except at the root.
    pub path: String,
}

impl SftpUrl {
    pub fn parse(input: &str) -> Option<SftpUrl> {
        if !is_sftp_path(input) {
            return None;
        }
        let fixed = input.trim().replace('\\', "/");
        let rest = &fixed[7..];
        let (authority_raw, path_part) = match rest.find('/') {
            Some(index) => (&rest[..index], &rest[index..]),
            None => (rest, "/"),
        };
        let (user, hostport) = match authority_raw.rfind('@') {
            Some(index) => (
                authority_raw[..index]
                    .split(':')
                    .next()
                    .filter(|user| !user.is_empty())
                    .map(str::to_string),
                &authority_raw[index + 1..],
            ),
            None => (None, authority_raw),
        };
        let (host, port) = match hostport.rsplit_once(':') {
            Some((host, port))
                if !port.is_empty() && port.chars().all(|ch| ch.is_ascii_digit()) =>
            {
                (host, port.parse().ok()?)
            }
            _ => (hostport, 22),
        };
        let host = host.trim_start_matches('[').trim_end_matches(']');
        if host.is_empty() {
            return None;
        }
        let mut path = path_part.to_string();
        while path.contains("//") {
            path = path.replace("//", "/");
        }
        while path.len() > 1 && path.ends_with('/') {
            path.pop();
        }
        let host_part = if port == 22 {
            host.to_string()
        } else {
            format!("{host}:{port}")
        };
        let authority = match &user {
            Some(user) => format!("{user}@{host_part}"),
            None => host_part,
        };
        Some(SftpUrl {
            host: host.to_string(),
            port,
            user,
            authority,
            path,
        })
    }

    /// The user to sign in as: the address's, or this computer's user name.
    pub fn user_name(&self) -> String {
        self.user
            .clone()
            .or_else(|| std::env::var("USERNAME").ok())
            .or_else(|| std::env::var("USER").ok())
            .unwrap_or_else(|| "root".to_string())
    }

    /// The connection key: `user@host:port`.
    pub fn target(&self) -> String {
        format!("{}@{}:{}", self.user_name(), self.host, self.port)
    }

    pub fn url_for(&self, path: &str) -> String {
        let path = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{path}")
        };
        format!("sftp://{}{}", self.authority, path)
    }

    pub fn url(&self) -> String {
        self.url_for(&self.path)
    }
}

fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("dfe-sftp")
            .enable_all()
            .build()
            .expect("SFTP runtime")
    })
}

struct Conn {
    handle: client::Handle<Client>,
    sftp: SftpSession,
}

fn pool() -> &'static Mutex<HashMap<String, Arc<Conn>>> {
    static POOL: OnceLock<Mutex<HashMap<String, Arc<Conn>>>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Keys the user has not said yes to yet: target -> (host, port, key).
fn pending_keys() -> &'static Mutex<HashMap<String, (String, u16, PublicKey)>> {
    static PENDING: OnceLock<Mutex<HashMap<String, (String, u16, PublicKey)>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

fn ssh_dir() -> Option<PathBuf> {
    dirs::home_dir().map(|home| home.join(".ssh"))
}

fn known_hosts() -> Result<PathBuf, String> {
    ssh_dir()
        .map(|dir| dir.join("known_hosts"))
        .ok_or_else(|| "no home folder".to_string())
}

/// Accept a server key the user just confirmed, writing it to known_hosts.
pub fn trust_key(target: &str, fingerprint: &str) -> Result<(), String> {
    let pending = pending_keys()
        .lock()
        .map_err(|_| "key store unavailable".to_string())?
        .remove(target)
        .ok_or_else(|| "That key question expired; connect again".to_string())?;
    let (host, port, key) = pending;
    if key.fingerprint(HashAlg::Sha256).to_string() != fingerprint {
        return Err("The server key changed between asks".to_string());
    }
    russh::keys::known_hosts::learn_known_hosts_path(&host, port, &key, known_hosts()?)
        .map_err(|error| error.to_string())
}

/// What the server's key turned out to be, read after a connection stopped.
#[derive(Default)]
enum KeyCheck {
    #[default]
    NotYet,
    Known,
    Unknown(PublicKey),
    Changed,
    Unreadable(String),
}

struct Client {
    host: String,
    port: u16,
    seen: Arc<Mutex<KeyCheck>>,
}

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let key = key.public_key();
        let check = match known_hosts() {
            Ok(path) => match russh::keys::known_hosts::check_known_hosts_path(
                &self.host,
                self.port,
                &key,
                &path,
            ) {
                Ok(true) => KeyCheck::Known,
                Ok(false)
                    if russh::keys::known_hosts::known_host_keys_path(
                        &self.host,
                        self.port,
                        &path,
                    )
                    .is_ok_and(|keys| !keys.is_empty()) =>
                {
                    KeyCheck::Changed
                }
                Ok(false) => KeyCheck::Unknown(key),
                Err(russh::keys::Error::KeyChanged { .. }) => KeyCheck::Changed,
                Err(error) => KeyCheck::Unreadable(error.to_string()),
            },
            Err(error) => KeyCheck::Unreadable(error),
        };
        let ok = matches!(check, KeyCheck::Known);
        if let Ok(mut seen) = self.seen.lock() {
            *seen = check;
        }
        Ok(ok)
    }
}

async fn connect(url: &SftpUrl) -> Result<Conn, String> {
    let target = url.target();
    let seen = Arc::new(Mutex::new(KeyCheck::NotYet));
    let config = Arc::new(client::Config {
        inactivity_timeout: None,
        ..Default::default()
    });
    let handler = Client {
        host: url.host.clone(),
        port: url.port,
        seen: seen.clone(),
    };
    let connected = client::connect(config, (url.host.as_str(), url.port), handler).await;
    let check = std::mem::take(&mut *seen.lock().unwrap_or_else(|error| error.into_inner()));
    let mut handle = match (connected, check) {
        (Ok(handle), KeyCheck::Known) => handle,
        (_, KeyCheck::Unknown(key)) => {
            let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
            let algorithm = key.algorithm().to_string();
            if let Ok(mut pending) = pending_keys().lock() {
                pending.insert(target.clone(), (url.host.clone(), url.port, key));
            }
            return Err(remote::asked(RemoteQuestion::UnknownKey {
                target,
                algorithm,
                fingerprint,
            }));
        }
        (_, KeyCheck::Changed) => {
            return Err(format!(
                "The key of {} differs from the one in known_hosts; not connected",
                url.host
            ))
        }
        (_, KeyCheck::Unreadable(error)) => return Err(format!("known_hosts: {error}")),
        (Err(error), _) => {
            return Err(format!(
                "SFTP connection to {}:{} failed: {error}",
                url.host, url.port
            ))
        }
        (Ok(_), KeyCheck::NotYet) => return Err("SFTP connection failed".to_string()),
    };

    let user = url.user_name();
    if let Ok(result) = handle.authenticate_none(user.as_str()).await {
        if result.success() {
            return open_session(handle).await;
        }
    }
    let rsa_hash = handle
        .best_supported_rsa_hash()
        .await
        .ok()
        .flatten()
        .flatten();
    if let Some(dir) = ssh_dir() {
        for name in KEY_FILES {
            let Ok(key) = russh::keys::load_secret_key(dir.join(name), None) else {
                continue;
            };
            let key = PrivateKeyWithHashAlg::new(Arc::new(key), rsa_hash);
            if let Ok(result) = handle.authenticate_publickey(user.as_str(), key).await {
                if result.success() {
                    return open_session(handle).await;
                }
            }
        }
    }
    match remote::password(&target) {
        Some(password) => {
            let ok = handle
                .authenticate_password(user.as_str(), password)
                .await
                .map_err(|error| format!("SFTP sign-in failed: {error}"))?
                .success();
            if !ok {
                remote::clear_password(&target);
                return Err(remote::asked(RemoteQuestion::Password {
                    target,
                    wrong: true,
                }));
            }
        }
        None => {
            return Err(remote::asked(RemoteQuestion::Password {
                target,
                wrong: false,
            }))
        }
    }
    open_session(handle).await
}

async fn open_session(handle: client::Handle<Client>) -> Result<Conn, String> {
    let channel = handle
        .channel_open_session()
        .await
        .map_err(|error| format!("SFTP channel failed: {error}"))?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|error| format!("SFTP subsystem failed: {error}"))?;
    let sftp = SftpSession::new(channel.into_stream())
        .await
        .map_err(|error| format!("SFTP session failed: {error}"))?;
    sftp.set_timeout(ASK_FOR_SECS);
    Ok(Conn {
        handle,
        sftp,
    })
}

async fn conn(url: &SftpUrl) -> Result<Arc<Conn>, String> {
    let target = url.target();
    if let Ok(pool) = pool().lock() {
        if let Some(existing) = pool.get(&target) {
            return Ok(existing.clone());
        }
    }
    let connection = tokio::time::timeout(CONNECT_FOR, connect(url))
        .await
        .map_err(|_| format!("Connecting to {} timed out", url.host))??;
    let connection = Arc::new(connection);
    if let Ok(mut pool) = pool().lock() {
        pool.insert(target, connection.clone());
    }
    Ok(connection)
}

fn drop_session(target: &str) {
    if let Ok(mut pool) = pool().lock() {
        pool.remove(target);
    }
}

fn says(error: &russh_sftp::client::error::Error) -> String {
    error.to_string()
}

/// `/~` and `/~/...` mean the server's home folder.
async fn real_path(sftp: &SftpSession, path: &str) -> Result<String, String> {
    let Some(rest) = path
        .strip_prefix("/~")
        .filter(|rest| rest.is_empty() || rest.starts_with('/'))
    else {
        return Ok(path.to_string());
    };
    let home = sftp
        .canonicalize(".")
        .await
        .map_err(|error| format!("SFTP home: {}", says(&error)))?;
    Ok(format!("{}{rest}", home.trim_end_matches('/')))
}

fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '/' | '\\' | ':'))
}

fn join(dir: &str, name: &str) -> String {
    if dir == "/" {
        format!("/{name}")
    } else {
        format!("{dir}/{name}")
    }
}

fn parent_url(url: &SftpUrl) -> Option<String> {
    if url.path == "/" {
        return None;
    }
    let parent = match url.path.rfind('/') {
        Some(0) => "/".to_string(),
        Some(index) => url.path[..index].to_string(),
        None => "/".to_string(),
    };
    Some(url.url_for(&parent))
}

fn entry_info(url: &SftpUrl, dir: &str, name: &str, is_dir: bool, size: u64, mtime: Option<u32>) -> EntryInfo {
    let path = join(dir, name);
    let extension = if is_dir {
        None
    } else {
        name.rsplit_once('.')
            .map(|(_, ext)| ext.to_lowercase())
            .filter(|ext| !ext.is_empty())
    };
    EntryInfo {
        name: name.to_string(),
        path: url.url_for(&path),
        kind: if is_dir {
            EntryKind::Directory
        } else {
            EntryKind::File
        },
        size: if is_dir { 0 } else { size },
        modified_ms: mtime.map(|seconds| u64::from(seconds) * 1000),
        created_ms: None,
        accessed_ms: None,
        extension,
        hidden: name.starts_with('.'),
        readonly: false,
        symlink: false,
    }
}

/// List one SFTP folder.
pub fn list(path: &str) -> Result<DirListing, String> {
    let url = SftpUrl::parse(path).ok_or_else(|| format!("Not an SFTP address: {path}"))?;
    runtime().block_on(async {
        let mut connection = conn(&url).await?;
        if connection.handle.is_closed() {
            drop_session(&url.target());
            connection = conn(&url).await?;
        }
        let dir = real_path(&connection.sftp, &url.path).await?;
        let read = connection
            .sftp
            .read_dir(dir.as_str())
            .await
            .map_err(|error| format!("SFTP {dir}: {}", says(&error)))?;
        let mut rows = Vec::new();
        for item in read {
            let name = item.file_name();
            if !safe_name(&name) {
                continue;
            }
            let mut meta = item.metadata();
            if item.file_type().is_symlink() {
                if let Ok(followed) = connection.sftp.metadata(join(&dir, &name)).await {
                    meta = followed;
                }
            }
            let is_dir = meta.is_dir();
            let size = meta.size.unwrap_or(0);
            rows.push(entry_info(
                &url,
                &dir,
                &name,
                is_dir,
                size,
                meta.mtime,
            ));
        }
        rows.sort_by(|a, b| {
            let a_dir = a.kind == EntryKind::Directory;
            let b_dir = b.kind == EntryKind::Directory;
            b_dir
                .cmp(&a_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(DirListing {
            path: url.url(),
            parent: parent_url(&url),
            entries: rows,
            read_errors: 0,
        })
    })
}

/// Run one operation on the server with the remote path of `url` resolved.
fn on_server<T>(
    url: &str,
    work: impl AsyncFnOnce(&SftpSession, String) -> Result<T, String>,
) -> Result<T, String> {
    let parsed = SftpUrl::parse(url).ok_or_else(|| format!("Not an SFTP address: {url}"))?;
    runtime().block_on(async {
        let mut connection = conn(&parsed).await?;
        if connection.handle.is_closed() {
            drop_session(&parsed.target());
            connection = conn(&parsed).await?;
        }
        let path = real_path(&connection.sftp, &parsed.path).await?;
        work(&connection.sftp, path).await
    })
}

/// Create a folder named `name` inside an SFTP folder.
pub fn make_dir(parent_url: &str, name: &str) -> Result<(), String> {
    if !safe_name(name) {
        return Err("That name can't be used".to_string());
    }
    on_server(parent_url, async |sftp, path| {
        let target = join(&path, name);
        sftp.create_dir(target.as_str())
            .await
            .map_err(|error| format!("SFTP mkdir {target}: {}", says(&error)))
    })
}

/// Delete a remote file, or a folder with everything inside it.
pub fn delete(url: &str, is_dir: bool) -> Result<(), String> {
    on_server(url, async |sftp, path| {
        if !is_dir {
            return sftp
                .remove_file(path.as_str())
                .await
                .map_err(|error| format!("SFTP delete {path}: {}", says(&error)));
        }
        delete_tree(sftp, path, 0).await
    })
}

fn delete_tree(
    sftp: &SftpSession,
    path: String,
    depth: u32,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + '_>> {
    Box::pin(async move {
        if depth > 64 {
            return Err("Folders are nested too deep to delete".to_string());
        }
        let own = sftp
            .symlink_metadata(path.as_str())
            .await
            .map_err(|error| format!("SFTP delete {path}: {}", says(&error)))?;
        if own.is_symlink() || !own.is_dir() {
            return sftp
                .remove_file(path.as_str())
                .await
                .map_err(|error| format!("SFTP delete {path}: {}", says(&error)));
        }
        let read = sftp
            .read_dir(path.as_str())
            .await
            .map_err(|error| format!("SFTP delete {path}: {}", says(&error)))?;
        let mut children = Vec::new();
        for item in read {
            let name = item.file_name();
            if safe_name(&name) {
                children.push(join(&path, &name));
            }
        }
        for child in children {
            delete_tree(sftp, child, depth + 1).await?;
        }
        sftp.remove_dir(path.as_str())
            .await
            .map_err(|error| format!("SFTP delete {path}: {}", says(&error)))
    })
}

/// Rename a remote entry inside its folder.
pub fn rename(url: &str, new_name: &str) -> Result<(), String> {
    if !safe_name(new_name) {
        return Err("That name can't be used".to_string());
    }
    on_server(url, async |sftp, path| {
        let parent = path
            .rsplit_once('/')
            .map_or("/", |(parent, _)| if parent.is_empty() { "/" } else { parent });
        let target = join(parent, new_name);
        sftp.rename(path.as_str(), target.as_str())
            .await
            .map_err(|error| format!("SFTP rename {path}: {}", says(&error)))
    })
}

/// Download the file at `url` to `dest`.
async fn fetch(sftp: &SftpSession, path: String, dest: &Path) -> Result<(), String> {
    use tokio::io::AsyncReadExt;
    let mut from = sftp
        .open(path.as_str())
        .await
        .map_err(|error| format!("SFTP download {path}: {}", says(&error)))?;
    let mut to = std::fs::File::create(dest).map_err(|error| error.to_string())?;
    let mut buffer = vec![0u8; 128 * 1024];
    loop {
        let read = from
            .read(&mut buffer)
            .await
            .map_err(|error| format!("SFTP download {path}: {error}"))?;
        if read == 0 {
            return Ok(());
        }
        std::io::Write::write_all(&mut to, &buffer[..read]).map_err(|error| error.to_string())?;
    }
}

/// A local temp copy of a remote file, fetched once and reused.
pub fn download_to_temp(url: &str) -> Result<PathBuf, String> {
    let parsed = SftpUrl::parse(url).ok_or_else(|| format!("Not an SFTP address: {url}"))?;
    let dest = remote::remote_cache_file(url);
    if dest.exists() {
        return Ok(dest);
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    on_server(url, async |sftp, path| {
        let _ = &parsed;
        fetch(sftp, path, &dest).await
    })?;
    Ok(dest)
}

/// Copy a local file or folder into an SFTP folder.
pub fn upload_local(local: &Path, dir_url: &str) -> Result<(), String> {
    let name = local
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .ok_or_else(|| "That file has no name".to_string())?;
    on_server(dir_url, async |sftp, path| {
        put_tree(sftp, local, join(&path, &name), 0).await
    })
}

fn put_tree<'a>(
    sftp: &'a SftpSession,
    local: &'a Path,
    remote_path: String,
    depth: u32,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>> {
    Box::pin(async move {
        if !local.is_dir() {
            return put_file(sftp, local, remote_path).await;
        }
        if depth > 64 {
            return Err("Folders are nested too deep to upload".to_string());
        }
        // Already-there folders are written into; a real failure shows on the files.
        let _ = sftp.create_dir(remote_path.as_str()).await;
        for child in std::fs::read_dir(local).map_err(|error| error.to_string())? {
            let child = child.map_err(|error| error.to_string())?.path();
            let name = child
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            put_tree(sftp, &child, join(&remote_path, &name), depth + 1).await?;
        }
        Ok(())
    })
}

async fn put_file(sftp: &SftpSession, local: &Path, remote: String) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;
    let mut from = std::fs::File::open(local).map_err(|error| error.to_string())?;
    let mut to = sftp
        .create(remote.as_str())
        .await
        .map_err(|error| format!("SFTP upload {remote}: {}", says(&error)))?;
    let mut buffer = vec![0u8; 128 * 1024];
    loop {
        let read = std::io::Read::read(&mut from, &mut buffer).map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        to.write_all(&buffer[..read])
            .await
            .map_err(|error| format!("SFTP upload {remote}: {error}"))?;
    }
    to.shutdown()
        .await
        .map_err(|error| format!("SFTP upload {remote}: {error}"))
}

/// The SFTP provider for the generic VFS trait.
#[derive(Debug, Default, Clone, Copy)]
pub struct SftpVfs;

impl VfsProvider for SftpVfs {
    fn list(&self, path: &str) -> Result<DirListing, VfsError> {
        list(path).map_err(VfsError::Unsupported)
    }

    fn metadata(&self, path: &str) -> Result<EntryInfo, VfsError> {
        let url = SftpUrl::parse(path)
            .ok_or_else(|| VfsError::Unsupported(format!("Not an SFTP address: {path}")))?;
        let name = url
            .path
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or("/")
            .to_string();
        if let Some(parent) = parent_url(&url) {
            let listing = list(&parent).map_err(VfsError::Unsupported)?;
            if let Some(entry) = listing.entries.into_iter().find(|entry| entry.name == name) {
                return Ok(entry);
            }
        }
        Ok(EntryInfo {
            name,
            path: url.url(),
            kind: EntryKind::Directory,
            size: 0,
            modified_ms: None,
            created_ms: None,
            accessed_ms: None,
            extension: None,
            hidden: false,
            readonly: false,
            symlink: false,
        })
    }

    fn open(&self, path: &str) -> Result<Box<dyn std::io::Read + Send>, VfsError> {
        let local = download_to_temp(path).map_err(VfsError::Unsupported)?;
        let file = std::fs::File::open(local)
            .map_err(|error| VfsError::Unsupported(error.to_string()))?;
        Ok(Box::new(file))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sftp_addresses_parse_with_user_port_and_path() {
        let url = SftpUrl::parse("sftp://me@host:2222/home/me").unwrap();
        assert_eq!(url.host, "host");
        assert_eq!(url.port, 2222);
        assert_eq!(url.user.as_deref(), Some("me"));
        assert_eq!(url.path, "/home/me");
        assert_eq!(url.target(), "me@host:2222");
        assert_eq!(url.url(), "sftp://me@host:2222/home/me");
        let plain = SftpUrl::parse("SFTP://nas.local/").unwrap();
        assert_eq!(plain.port, 22);
        assert_eq!(plain.path, "/");
        assert_eq!(plain.url(), "sftp://nas.local/");
        assert!(SftpUrl::parse("ftp://host").is_none());
    }

    #[test]
    fn remote_names_that_would_escape_are_refused() {
        assert!(safe_name("notes.txt"));
        assert!(!safe_name(".."));
        assert!(!safe_name("a/b"));
        assert!(!safe_name("C:\\Windows"));
        assert_eq!(join("/", "a"), "/a");
        assert_eq!(join("/home/me", "a"), "/home/me/a");
    }
}
