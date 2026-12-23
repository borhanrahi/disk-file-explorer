//! FTP browsing: `ftp://[user@]host[:port]/path` opens like a folder.
//!
//! A small FTP client over plain TCP (RFC 959) with passive data connections.
//! One connection is kept per `user@host:port` so the password is asked once.
//! The password never touches disk; the UI stores it with
//! [`crate::remote::set_password`] when a listing asks for one.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use dfe_core::{DirListing, EntryInfo, EntryKind};

use crate::remote::{self, RemoteQuestion};
use crate::{VfsError, VfsProvider};

const CONNECT_FOR: Duration = Duration::from_secs(15);
const ANSWER_FOR: Duration = Duration::from_secs(25);

/// True for `ftp://` addresses.
pub fn is_ftp_path(path: &str) -> bool {
    path.len() >= 6 && path[..6].eq_ignore_ascii_case("ftp://")
}

/// A parsed FTP address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FtpUrl {
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
    /// `user@host:port` as typed (no password), for rebuilding URLs.
    pub authority: String,
    /// Always starts with `/`, no trailing `/` except at the root.
    pub path: String,
}

impl FtpUrl {
    pub fn parse(input: &str) -> Option<FtpUrl> {
        if !is_ftp_path(input) {
            return None;
        }
        let fixed = input.trim().replace('\\', "/");
        let rest = &fixed[6..];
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
            _ => (hostport, 21),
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
        let host_part = if port == 21 {
            host.to_string()
        } else {
            format!("{host}:{port}")
        };
        let authority = match &user {
            Some(user) => format!("{user}@{host_part}"),
            None => host_part,
        };
        Some(FtpUrl {
            host: host.to_string(),
            port,
            user,
            authority,
            path,
        })
    }

    pub fn user_name(&self) -> String {
        self.user.clone().unwrap_or_else(|| "anonymous".to_string())
    }

    /// The connection key: `user@host:port`.
    pub fn target(&self) -> String {
        format!("{}@{}:{}", self.user_name(), self.host, self.port)
    }

    /// The URL of a path on this same server.
    pub fn url_for(&self, path: &str) -> String {
        let path = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{path}")
        };
        format!("ftp://{}{}", self.authority, path)
    }

    pub fn url(&self) -> String {
        self.url_for(&self.path)
    }
}

struct FtpStream {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
}

impl FtpStream {
    fn connect(host: &str, port: u16) -> Result<FtpStream, String> {
        use std::net::ToSocketAddrs;
        let address = (host, port)
            .to_socket_addrs()
            .map_err(|error| format!("Could not resolve {host}:{port}: {error}"))?
            .next()
            .ok_or_else(|| format!("Could not resolve {host}:{port}"))?;
        let stream = TcpStream::connect_timeout(&address, CONNECT_FOR)
            .map_err(|error| format!("Could not reach {host}:{port}: {error}"))?;
        stream.set_read_timeout(Some(ANSWER_FOR)).ok();
        stream.set_write_timeout(Some(ANSWER_FOR)).ok();
        let writer = stream
            .try_clone()
            .map_err(|error| format!("FTP connection failed: {error}"))?;
        let mut ftp = FtpStream {
            reader: BufReader::new(stream),
            writer,
        };
        let (code, message) = ftp.read_reply()?;
        if code != 220 {
            return Err(format!(
                "FTP server refused the connection ({code}): {message}"
            ));
        }
        Ok(ftp)
    }

    fn read_reply(&mut self) -> Result<(u16, String), String> {
        let mut code = 0u16;
        let mut message = String::new();
        loop {
            let mut line = String::new();
            let read = self
                .reader
                .read_line(&mut line)
                .map_err(|error| format!("FTP read failed: {error}"))?;
            if read == 0 {
                return Err("The FTP server closed the connection".to_string());
            }
            let line = line.trim_end_matches(['\r', '\n']);
            if code == 0 {
                code = line
                    .get(..3)
                    .and_then(|text| text.parse().ok())
                    .ok_or_else(|| format!("Unexpected FTP reply: {line}"))?;
                message.push_str(line.get(4..).unwrap_or(""));
            } else {
                message.push('\n');
                message.push_str(line.get(4..).unwrap_or(line));
            }
            let continued = line.as_bytes().get(3) == Some(&b'-');
            if !continued {
                break;
            }
        }
        Ok((code, message))
    }

    fn send(&mut self, command: &str) -> Result<(), String> {
        self.writer
            .write_all(format!("{command}\r\n").as_bytes())
            .and_then(|_| self.writer.flush())
            .map_err(|error| format!("FTP send failed: {error}"))
    }

    fn command(&mut self, command: &str) -> Result<(u16, String), String> {
        self.send(command)?;
        self.read_reply()
    }

    fn expect(&mut self, command: &str, ok: &[u16]) -> Result<String, String> {
        let (code, message) = self.command(command)?;
        if ok.contains(&code) {
            Ok(message)
        } else {
            Err(format!("FTP {command} failed ({code}): {message}"))
        }
    }

    /// Open a passive data connection the server is listening on.
    fn passive(&mut self) -> Result<TcpStream, String> {
        let (code, message) = self.command("PASV")?;
        if code != 227 {
            return Err(format!("FTP PASV failed ({code}): {message}"));
        }
        let open = message
            .find('(')
            .ok_or_else(|| format!("FTP PASV reply had no address: {message}"))?;
        let close = message[open..]
            .find(')')
            .map(|index| open + index)
            .ok_or_else(|| format!("FTP PASV reply had no address: {message}"))?;
        let numbers: Vec<u32> = message[open + 1..close]
            .split(',')
            .filter_map(|part| part.trim().parse().ok())
            .collect();
        if numbers.len() != 6 {
            return Err(format!("FTP PASV reply had no address: {message}"));
        }
        let mut host = format!(
            "{}.{}.{}.{}",
            numbers[0], numbers[1], numbers[2], numbers[3]
        );
        if host.starts_with("0.") || numbers[0] == 0 {
            if let Ok(peer) = self.writer.peer_addr() {
                host = peer.ip().to_string();
            }
        }
        let port = (numbers[4] * 256 + numbers[5]) as u16;
        let data = TcpStream::connect((host.as_str(), port))
            .map_err(|error| format!("FTP data connection to {host}:{port} failed: {error}"))?;
        data.set_read_timeout(Some(ANSWER_FOR)).ok();
        data.set_write_timeout(Some(ANSWER_FOR)).ok();
        Ok(data)
    }

    fn cwd(&mut self, path: &str) -> Result<(), String> {
        let (code, message) = self.command(&format!("CWD {path}"))?;
        if code == 250 || code == 200 {
            Ok(())
        } else {
            Err(format!("FTP CWD to {path} failed ({code}): {message}"))
        }
    }
}

fn pool() -> &'static Mutex<HashMap<String, Arc<Mutex<FtpStream>>>> {
    static POOL: OnceLock<Mutex<HashMap<String, Arc<Mutex<FtpStream>>>>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(HashMap::new()))
}

fn drop_session(target: &str) {
    if let Ok(mut pool) = pool().lock() {
        pool.remove(target);
    }
}

fn session(url: &FtpUrl) -> Result<Arc<Mutex<FtpStream>>, String> {
    let target = url.target();
    if let Ok(pool) = pool().lock() {
        if let Some(existing) = pool.get(&target) {
            return Ok(existing.clone());
        }
    }
    let mut stream = FtpStream::connect(&url.host, url.port)?;
    let (code, message) = stream.command(&format!("USER {}", url.user_name()))?;
    match code {
        230 => {}
        331 | 332 => {
            let anonymous = url.user.is_none();
            let password =
                remote::password(&target).or_else(|| anonymous.then(|| "anonymous@".to_string()));
            let Some(password) = password else {
                return Err(remote::asked(RemoteQuestion::Password {
                    target,
                    wrong: false,
                }));
            };
            let (code, _message) = stream.command(&format!("PASS {password}"))?;
            if code != 230 && code != 202 {
                if !anonymous {
                    remote::clear_password(&target);
                }
                return Err(remote::asked(RemoteQuestion::Password {
                    target,
                    wrong: true,
                }));
            }
        }
        _ => {
            return Err(format!(
                "FTP login to {} failed ({code}): {message}",
                url.host
            ));
        }
    }
    stream.expect("TYPE I", &[200])?;
    let connection = Arc::new(Mutex::new(stream));
    if let Ok(mut pool) = pool().lock() {
        pool.insert(target, connection.clone());
    }
    Ok(connection)
}

/// Run one operation on a pooled connection, retrying on a dropped socket.
fn with_connection<T>(
    url: &FtpUrl,
    mut work: impl FnMut(&mut FtpStream) -> Result<T, String>,
) -> Result<T, String> {
    let connection = session(url)?;
    let first = {
        let mut guard = connection
            .lock()
            .map_err(|_| "FTP session lock poisoned".to_string())?;
        work(&mut guard)
    };
    match first {
        Ok(value) => Ok(value),
        Err(error) => {
            let retryable = error.contains("closed the connection")
                || error.contains("FTP read failed")
                || error.contains("FTP send failed");
            if retryable {
                drop_session(&url.target());
                let connection = session(url)?;
                let mut guard = connection
                    .lock()
                    .map_err(|_| "FTP session lock poisoned".to_string())?;
                work(&mut guard)
            } else {
                Err(error)
            }
        }
    }
}

/// One row of a LIST reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FtpEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: Option<u64>,
}

/// Parse a `LIST` listing in either UNIX `ls -l` or DOS style.
pub fn parse_listing(text: &str) -> Vec<FtpEntry> {
    let mut entries = Vec::new();
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            continue;
        }
        let entry = if line.starts_with("total ") {
            continue;
        } else if line.starts_with(['d', '-', 'l', 'b', 'c', 'p', 's']) && line.len() > 40 {
            parse_unix_line(line)
        } else {
            parse_dos_line(line)
        };
        if let Some(entry) = entry {
            if entry.name != "." && entry.name != ".." && !entry.name.is_empty() {
                entries.push(entry);
            }
        }
    }
    entries
}

fn parse_unix_line(line: &str) -> Option<FtpEntry> {
    // permissions links owner group size month day time/year name
    let mut fields = Vec::new();
    let mut rest = line;
    for _ in 0..8 {
        let rest_trim = rest.trim_start();
        let end = rest_trim.find(char::is_whitespace)?;
        fields.push(&rest_trim[..end]);
        rest = &rest_trim[end..];
    }
    let name_part = rest.trim_start();
    if name_part.is_empty() {
        return None;
    }
    let is_dir = line.starts_with('d');
    let size = fields[4].parse().unwrap_or(0);
    let month = month_number(fields[5]);
    let day: u32 = fields[6].parse().ok()?;
    let year_or_time = fields[7];
    let modified_ms = month.and_then(|month| {
        let (year, hour, minute) = if let Some((hour, minute)) = year_or_time.split_once(':') {
            let now = current_year_and_month();
            let year = now.0;
            (year, hour.parse().ok()?, minute.parse().ok()?)
        } else {
            (year_or_time.parse().ok()?, 0, 0)
        };
        date_ms(year, month, day, hour, minute)
    });
    let name = if let Some((link, _)) = name_part.split_once(" -> ") {
        link
    } else {
        name_part
    };
    Some(FtpEntry {
        name: name.trim().to_string(),
        is_dir,
        size,
        modified_ms,
    })
}

fn parse_dos_line(line: &str) -> Option<FtpEntry> {
    // 01-02-24  12:00PM       <DIR>          name
    let date = line.split_whitespace().next()?;
    let mut parts = line.splitn(4, char::is_whitespace);
    let _date = parts.next()?;
    let time = parts.next()?.trim();
    let _ = time;
    let rest = line.trim_start();
    // Everything after the date and time.
    let mut seen = 0;
    let mut index = 0usize;
    let bytes = rest.as_bytes();
    while index < bytes.len() && seen < 2 {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        while index < bytes.len() && !bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        seen += 1;
    }
    let after_time = rest.get(index..)?.trim_start();
    let mut split = after_time.splitn(2, char::is_whitespace);
    let size_or_dir = split.next()?;
    let name = split.next()?.trim();
    if name.is_empty() {
        return None;
    }
    let is_dir = size_or_dir.eq_ignore_ascii_case("<DIR>");
    let size = if is_dir {
        0
    } else {
        size_or_dir.parse().unwrap_or(0)
    };
    let modified_ms = parse_dos_date(date);
    Some(FtpEntry {
        name: name.to_string(),
        is_dir,
        size,
        modified_ms,
    })
}

fn month_number(name: &str) -> Option<u32> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let key = name.get(..3)?.to_lowercase();
    MONTHS
        .iter()
        .position(|month| *month == key)
        .map(|index| index as u32 + 1)
}

fn current_year_and_month() -> (i64, u32) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let (year, month, _) = civil_from_days(days);
    (year, month)
}

/// Days since 1970-01-01 for a civil date.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

fn date_ms(year: i64, month: u32, day: u32, hour: u32, minute: u32) -> Option<u64> {
    let days = days_from_civil(year, month, day);
    let secs = days * 86_400 + i64::from(hour) * 3600 + i64::from(minute) * 60;
    u64::try_from(secs).ok().map(|secs| secs * 1000)
}

fn parse_dos_date(text: &str) -> Option<u64> {
    // MM-DD-YY[YY]
    let sep = if text.contains('-') { '-' } else { '/' };
    let mut parts = text.split(sep);
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    let year_part = parts.next()?;
    let mut year: i64 = year_part.parse().ok()?;
    if year < 100 {
        year += if year < 70 { 2000 } else { 1900 };
    }
    date_ms(year, month, day, 0, 0)
}

fn parent_url(url: &FtpUrl) -> Option<String> {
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

/// List one FTP folder.
pub fn list(path: &str) -> Result<DirListing, String> {
    let url = FtpUrl::parse(path).ok_or_else(|| format!("Not an FTP address: {path}"))?;
    let entries = with_connection(&url, |ftp| {
        ftp.cwd(&url.path)?;
        let mut data = ftp.passive()?;
        let (code, message) = ftp.command("LIST")?;
        if code >= 400 {
            return Err(format!("FTP LIST failed ({code}): {message}"));
        }
        let mut buffer = Vec::new();
        data.read_to_end(&mut buffer)
            .map_err(|error| format!("FTP download of the listing failed: {error}"))?;
        let (code, message) = ftp.read_reply()?;
        if code >= 400 {
            return Err(format!("FTP LIST failed ({code}): {message}"));
        }
        Ok(String::from_utf8_lossy(&buffer).to_string())
    })?;
    let mut rows = parse_listing(&entries);
    rows.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    let entries = rows
        .into_iter()
        .map(|entry| {
            let child = join_remote(&url.path, &entry.name);
            let extension = if entry.is_dir {
                None
            } else {
                entry
                    .name
                    .rsplit_once('.')
                    .map(|(_, ext)| ext.to_lowercase())
                    .filter(|ext| !ext.is_empty())
            };
            EntryInfo {
                name: entry.name,
                path: url.url_for(&child),
                kind: if entry.is_dir {
                    EntryKind::Directory
                } else {
                    EntryKind::File
                },
                size: entry.size,
                modified_ms: entry.modified_ms,
                created_ms: None,
                accessed_ms: None,
                extension,
                hidden: false,
                readonly: false,
                symlink: false,
            }
        })
        .collect();
    Ok(DirListing {
        path: url.url(),
        parent: parent_url(&url),
        entries,
        read_errors: 0,
    })
}

fn join_remote(dir: &str, name: &str) -> String {
    if dir == "/" {
        format!("/{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// Make a folder at an `ftp://` URL.
pub fn make_dir(url: &str) -> Result<(), String> {
    let parsed = FtpUrl::parse(url).ok_or_else(|| format!("Not an FTP address: {url}"))?;
    with_connection(&parsed, |ftp| {
        let (code, message) = ftp.command(&format!("MKD {}", parsed.path))?;
        if code == 257 || code == 250 {
            Ok(())
        } else {
            Err(format!("FTP MKD failed ({code}): {message}"))
        }
    })
}

/// Delete a file or an empty folder at an `ftp://` URL.
pub fn delete(url: &str, is_dir: bool) -> Result<(), String> {
    let parsed = FtpUrl::parse(url).ok_or_else(|| format!("Not an FTP address: {url}"))?;
    with_connection(&parsed, |ftp| {
        let command = if is_dir { "RMD" } else { "DELE" };
        let (code, message) = ftp.command(&format!("{command} {}", parsed.path))?;
        if code == 250 || code == 200 {
            Ok(())
        } else {
            Err(format!("FTP {command} failed ({code}): {message}"))
        }
    })
}

/// Rename an `ftp://` entry inside its folder.
pub fn rename(url: &str, new_name: &str) -> Result<(), String> {
    let parsed = FtpUrl::parse(url).ok_or_else(|| format!("Not an FTP address: {url}"))?;
    let parent = match parsed.path.rfind('/') {
        Some(0) => "/".to_string(),
        Some(index) => parsed.path[..index].to_string(),
        None => "/".to_string(),
    };
    let target = join_remote(&parent, new_name);
    with_connection(&parsed, |ftp| {
        ftp.expect(&format!("RNFR {}", parsed.path), &[350])?;
        let (code, message) = ftp.command(&format!("RNTO {target}"))?;
        if code == 250 {
            Ok(())
        } else {
            Err(format!("FTP RNTO failed ({code}): {message}"))
        }
    })
}

/// Download one remote file into `dest`.
fn download_to(url: &FtpUrl, dest: &Path) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    with_connection(url, |ftp| {
        let mut data = ftp.passive()?;
        let (code, message) = ftp.command(&format!("RETR {}", url.path))?;
        if code >= 400 {
            return Err(format!("FTP RETR failed ({code}): {message}"));
        }
        let mut file = std::fs::File::create(dest).map_err(|error| error.to_string())?;
        std::io::copy(&mut data, &mut file).map_err(|error| error.to_string())?;
        let (code, message) = ftp.read_reply()?;
        if code >= 400 {
            return Err(format!("FTP RETR failed ({code}): {message}"));
        }
        Ok(())
    })
}

/// A local temp copy of a remote file, fetched once and reused.
pub fn download_to_temp(url: &str) -> Result<PathBuf, String> {
    let parsed = FtpUrl::parse(url).ok_or_else(|| format!("Not an FTP address: {url}"))?;
    let dest = remote::remote_cache_file(url);
    if dest.exists() {
        return Ok(dest);
    }
    download_to(&parsed, &dest)?;
    Ok(dest)
}

/// Upload a local file to a folder URL.
fn upload_file(url: &FtpUrl, local: &Path) -> Result<(), String> {
    let name = local
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .ok_or_else(|| "That file has no name".to_string())?;
    let target = join_remote(&url.path, &name);
    with_connection(url, |ftp| {
        let mut data = ftp.passive()?;
        let (code, message) = ftp.command(&format!("STOR {target}"))?;
        if code >= 400 {
            return Err(format!("FTP STOR failed ({code}): {message}"));
        }
        let mut file = std::fs::File::open(local).map_err(|error| error.to_string())?;
        std::io::copy(&mut file, &mut data).map_err(|error| error.to_string())?;
        drop(data);
        let (code, message) = ftp.read_reply()?;
        if code >= 400 {
            return Err(format!("FTP STOR failed ({code}): {message}"));
        }
        Ok(())
    })
}

fn make_dir_path(url: &FtpUrl, name: &str) -> Result<(), String> {
    let target = join_remote(&url.path, name);
    with_connection(url, |ftp| {
        let (code, message) = ftp.command(&format!("MKD {target}"))?;
        if code == 257 || code == 250 {
            Ok(())
        } else {
            Err(format!("FTP MKD failed ({code}): {message}"))
        }
    })
}

/// Copy a local file or folder into an `ftp://` folder, creating folders.
pub fn upload_local(local: &Path, dir_url: &str) -> Result<(), String> {
    let url = FtpUrl::parse(dir_url).ok_or_else(|| format!("Not an FTP address: {dir_url}"))?;
    if local.is_dir() {
        for child in std::fs::read_dir(local).map_err(|error| error.to_string())? {
            let child = child.map_err(|error| error.to_string())?.path();
            upload_local(&child, dir_url)?;
        }
        Ok(())
    } else {
        upload_file(&url, local)
    }
}

/// Create a folder named `name` inside an `ftp://` folder, making sure the
/// folder exists first (a helper for uploads that create directories).
pub fn create_dir_named(dir_url: &str, name: &str) -> Result<(), String> {
    let url = FtpUrl::parse(dir_url).ok_or_else(|| format!("Not an FTP address: {dir_url}"))?;
    make_dir_path(&url, name)
}

/// The FTP provider for the generic VFS trait (used by the explorer tab load).
#[derive(Debug, Default, Clone, Copy)]
pub struct FtpVfs;

impl VfsProvider for FtpVfs {
    fn list(&self, path: &str) -> Result<DirListing, VfsError> {
        list(path).map_err(VfsError::Unsupported)
    }

    fn metadata(&self, path: &str) -> Result<EntryInfo, VfsError> {
        let url = FtpUrl::parse(path)
            .ok_or_else(|| VfsError::Unsupported(format!("Not an FTP address: {path}")))?;
        let parent = parent_url(&url);
        let name = url
            .path
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or("/")
            .to_string();
        if let Some(parent_url) = parent {
            let listing = list(&parent_url).map_err(VfsError::Unsupported)?;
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

    fn open(&self, path: &str) -> Result<Box<dyn Read + Send>, VfsError> {
        let local = download_to_temp(path).map_err(VfsError::Unsupported)?;
        let file =
            std::fs::File::open(local).map_err(|error| VfsError::Unsupported(error.to_string()))?;
        Ok(Box::new(file))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ftp_addresses_parse_with_user_port_and_path() {
        let url = FtpUrl::parse("ftp://me@host:2121/pub/files/").unwrap();
        assert_eq!(url.host, "host");
        assert_eq!(url.port, 2121);
        assert_eq!(url.user.as_deref(), Some("me"));
        assert_eq!(url.path, "/pub/files");
        assert_eq!(url.target(), "me@host:2121");
        assert_eq!(url.url(), "ftp://me@host:2121/pub/files");
        let plain = FtpUrl::parse("FTP://nas.local").unwrap();
        assert_eq!(plain.port, 21);
        assert_eq!(plain.path, "/");
        assert_eq!(plain.user_name(), "anonymous");
        assert!(FtpUrl::parse("sftp://host").is_none());
    }

    #[test]
    fn unix_listings_parse_folders_sizes_dates_and_spaces() {
        let text = "drwxr-xr-x 2 ftp ftp 4096 Mar 15 2024 my folder\r\n\
                    -rw-r--r-- 1 ftp ftp  1234 Mar 15 12:30 report final.pdf\r\n\
                    lrwxrwxrwx 1 ftp ftp     7 Mar 15 2024 link -> /etc\r\n";
        let rows = parse_listing(text);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].name, "my folder");
        assert!(rows[0].is_dir);
        assert_eq!(rows[1].name, "report final.pdf");
        assert_eq!(rows[1].size, 1234);
        assert!(rows[1].modified_ms.is_some());
        assert_eq!(rows[2].name, "link");
    }

    #[test]
    fn dos_listings_parse_directories_and_sizes() {
        let text = "03-15-24  02:30PM       <DIR>          Documents\r\n\
                    03-15-24  02:31PM             2048 notes.txt\r\n";
        let rows = parse_listing(text);
        assert_eq!(rows.len(), 2);
        assert!(rows[0].is_dir);
        assert_eq!(rows[0].name, "Documents");
        assert_eq!(rows[1].name, "notes.txt");
        assert_eq!(rows[1].size, 2048);
        assert!(rows[1].modified_ms.is_some());
    }

    #[test]
    fn remote_paths_join_and_resolve_parents() {
        assert_eq!(join_remote("/", "a.txt"), "/a.txt");
        assert_eq!(join_remote("/pub", "a.txt"), "/pub/a.txt");
        let url = FtpUrl::parse("ftp://host/pub/docs").unwrap();
        assert_eq!(parent_url(&url).as_deref(), Some("ftp://host/pub"));
        let root = FtpUrl::parse("ftp://host/").unwrap();
        assert_eq!(parent_url(&root), None);
    }
}
