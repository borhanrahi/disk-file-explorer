//! Install traces: what a monitored install changed, stored on disk and
//! exchanged as portable `.prunetraces` files.

use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use dfe_core::InstalledApp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const TRACE_FILE_FORMAT: &str = "prune-install-traces";
pub const TRACE_FILE_VERSION: u32 = 1;
pub const TRACE_FILE_EXTENSION: &str = ".prunetraces";
pub const MAX_TRACE_FILE_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_TRACES_PER_FILE: usize = 1000;

const TRACE_VERSION: u32 = 1;
const MAX_FILES: usize = 5000;
const MAX_REGISTRY: usize = 5000;
const MAX_SERVICES: usize = 1000;
const MAX_TASKS: usize = 1000;
const MAX_ALSO_INSTALLED: usize = 200;
const MAX_PATH_CHARS: usize = 4096;
const MAX_TEXT_CHARS: usize = 1024;
const MAX_COMMAND_CHARS: usize = 8192;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TraceProgram {
    pub name: String,
    pub publisher: Option<String>,
    pub version: Option<String>,
    pub install_location: Option<String>,
    pub uninstall_string: Option<String>,
    pub key: String,
    pub registry_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TraceFileEntry {
    pub path: String,
    pub is_directory: bool,
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TraceRegistryEntry {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TraceService {
    pub name: String,
    pub path_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TraceTask {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InstallTrace {
    pub id: String,
    pub version: u32,
    pub created_at: u64,
    pub duration_ms: u64,
    pub installer: String,
    pub program: Option<TraceProgram>,
    pub also_installed: Vec<String>,
    pub files: Vec<TraceFileEntry>,
    pub modified_file_count: u64,
    pub registry: Vec<TraceRegistryEntry>,
    pub services: Vec<TraceService>,
    pub tasks: Vec<TraceTask>,
    pub partial: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceSummary {
    pub id: String,
    pub created_at: u64,
    pub installer: String,
    pub program_name: Option<String>,
    pub publisher: Option<String>,
    pub version: Option<String>,
    pub registry_key: Option<String>,
    pub also_installed: Vec<String>,
    pub file_count: usize,
    pub registry_count: usize,
    pub task_count: usize,
    pub service_count: usize,
    pub partial: bool,
    pub imported_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TraceFileFinding {
    pub path: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TraceFindings {
    pub files: Vec<TraceFileFinding>,
    pub registry: Vec<TraceRegistryEntry>,
    pub tasks: Vec<TraceTask>,
    pub services: Vec<TraceService>,
    pub imported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TraceImportSummary {
    pub imported: usize,
    pub skipped: usize,
    pub rejected: usize,
    pub not_installed: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceFileError {
    pub code: &'static str,
    pub message: String,
}

impl TraceFileError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for TraceFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for TraceFileError {}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

static TRACE_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn new_trace_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    let count = TRACE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());
    let mut z = nanos
        ^ count.wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ pid.wrapping_shl(32)
        ^ 0x2545_F491_4F6C_DD1D;
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    format!("{z:016x}")
}

pub fn is_trace_id(value: &str) -> bool {
    value.len() == 16
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub fn trace_root() -> Option<PathBuf> {
    crate::data_dir().map(|dir| dir.join("install-traces"))
}

fn root_or_default(root: Option<&Path>) -> Option<PathBuf> {
    root.map(Path::to_path_buf).or_else(trace_root)
}

pub fn save_trace(trace: &InstallTrace) -> Result<(), String> {
    let root = trace_root().ok_or_else(|| "No local data directory".to_string())?;
    save_trace_in(&root, trace)
}

pub fn save_trace_in(root: &Path, trace: &InstallTrace) -> Result<(), String> {
    if !is_trace_id(&trace.id) {
        return Err("A trace needs a valid id.".to_string());
    }
    std::fs::create_dir_all(root).map_err(|error| error.to_string())?;
    let text = serde_json::to_string(trace).map_err(|error| error.to_string())?;
    let target = root.join(format!("{}.json", trace.id));
    let temp = root.join(format!("{}.{}.tmp", trace.id, std::process::id()));
    std::fs::write(&temp, text).map_err(|error| error.to_string())?;
    if let Err(error) = std::fs::rename(&temp, &target) {
        let _ = std::fs::remove_file(&temp);
        return Err(error.to_string());
    }
    Ok(())
}

pub fn get_trace(id: &str) -> Option<InstallTrace> {
    get_trace_in(&trace_root()?, id)
}

pub fn get_trace_in(root: &Path, id: &str) -> Option<InstallTrace> {
    if !is_trace_id(id) {
        return None;
    }
    let bytes = std::fs::read(root.join(format!("{id}.json"))).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn stored_traces_in(root: &Path) -> Vec<InstallTrace> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut traces = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(id) = name.strip_suffix(".json") else {
            continue;
        };
        if !is_trace_id(id) {
            continue;
        }
        if let Some(trace) = get_trace_in(root, id) {
            traces.push(trace);
        }
    }
    traces.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    traces
}

fn summary_of(trace: &InstallTrace) -> TraceSummary {
    TraceSummary {
        id: trace.id.clone(),
        created_at: trace.created_at,
        installer: trace.installer.clone(),
        program_name: trace.program.as_ref().map(|program| program.name.clone()),
        publisher: trace
            .program
            .as_ref()
            .and_then(|program| program.publisher.clone()),
        version: trace
            .program
            .as_ref()
            .and_then(|program| program.version.clone()),
        registry_key: trace.program.as_ref().and_then(|program| {
            program
                .registry_key
                .clone()
                .or_else(|| Some(program.key.clone()))
        }),
        also_installed: trace.also_installed.clone(),
        file_count: trace.files.len(),
        registry_count: trace.registry.len(),
        task_count: trace.tasks.len(),
        service_count: trace.services.len(),
        partial: trace.partial,
        imported_at: trace.imported_at,
    }
}

pub fn list_traces() -> Vec<TraceSummary> {
    trace_root()
        .map(|root| list_traces_in(&root))
        .unwrap_or_default()
}

pub fn list_traces_in(root: &Path) -> Vec<TraceSummary> {
    stored_traces_in(root).iter().map(summary_of).collect()
}

pub fn delete_trace(id: &str) -> bool {
    trace_root()
        .map(|root| delete_trace_in(&root, id))
        .unwrap_or(false)
}

pub fn delete_trace_in(root: &Path, id: &str) -> bool {
    if !is_trace_id(id) {
        return false;
    }
    let file = root.join(format!("{id}.json"));
    if !file.is_file() {
        return false;
    }
    std::fs::remove_file(file).is_ok()
}

/* --------------------------------------------------------------- matching */

/// A registry key compared however it is spelled: HKEY_LOCAL_MACHINE or
/// HKLM:, any case, any run of slashes, no trailing one.
pub fn canonical_key(key: &str) -> String {
    let lower = key.trim().to_lowercase().replace('/', "\\");
    let mut collapsed = String::with_capacity(lower.len());
    let mut previous_slash = false;
    for ch in lower.chars() {
        if ch == '\\' {
            if !previous_slash {
                collapsed.push(ch);
            }
            previous_slash = true;
        } else {
            collapsed.push(ch);
            previous_slash = false;
        }
    }
    let mut key = collapsed;
    if key.starts_with("hkey_local_machine") {
        key = format!("hklm{}", &key["hkey_local_machine".len()..]);
    } else if key.starts_with("hkey_current_user") {
        key = format!("hkcu{}", &key["hkey_current_user".len()..]);
    }
    if let Some(rest) = key.strip_prefix("hklm:") {
        key = format!("hklm{rest}");
    } else if let Some(rest) = key.strip_prefix("hkcu:") {
        key = format!("hkcu{rest}");
    }
    key.trim_end_matches('\\').to_string()
}

/// The hive spelling this app uses for an installed row's id, when it is a
/// registry entry: `HKLM\...` becomes `HKEY_LOCAL_MACHINE\...`.
pub fn installed_app_registry_key(app: &InstalledApp) -> Option<String> {
    if let Some(rest) = app.id.strip_prefix("HKLM\\") {
        Some(format!("HKEY_LOCAL_MACHINE\\{rest}"))
    } else if let Some(rest) = app.id.strip_prefix("HKCU\\") {
        Some(format!("HKEY_CURRENT_USER\\{rest}"))
    } else if app.id.starts_with("HKEY_LOCAL_MACHINE\\")
        || app.id.starts_with("HKEY_CURRENT_USER\\")
    {
        Some(app.id.clone())
    } else {
        None
    }
}

fn to_hive_spelling(ps_key: &str) -> Option<String> {
    let lower = ps_key.to_lowercase();
    if lower.starts_with("hklm:\\") {
        Some(format!("HKEY_LOCAL_MACHINE\\{}", &ps_key[6..]))
    } else if lower.starts_with("hkcu:\\") {
        Some(format!("HKEY_CURRENT_USER\\{}", &ps_key[6..]))
    } else {
        None
    }
}

/// The `HKLM:\...` spelling of one of this PC's installed rows, when its id
/// names a registry uninstall key.
pub fn installed_app_ps_key(app: &InstalledApp) -> Option<String> {
    let hive = installed_app_registry_key(app)?;
    if let Some(rest) = hive.strip_prefix("HKEY_LOCAL_MACHINE\\") {
        Some(format!("HKLM:\\{rest}"))
    } else if let Some(rest) = hive.strip_prefix("HKEY_CURRENT_USER\\") {
        Some(format!("HKCU:\\{rest}"))
    } else {
        None
    }
}

fn same_text(a: Option<&str>, b: Option<&str>) -> bool {
    a.unwrap_or("").trim().to_lowercase() == b.unwrap_or("").trim().to_lowercase()
}

/// Links a trace to one of this PC's programs: by key first, then by a
/// unique name (and publisher, when the name is ambiguous). The bool is
/// `None` for a portable trace naming no program, otherwise whether it is
/// installed here.
pub fn relink_trace(
    trace: &InstallTrace,
    programs: &[InstalledApp],
) -> (InstallTrace, Option<bool>) {
    let Some(program) = &trace.program else {
        return (trace.clone(), None);
    };
    let wanted = canonical_key(program.registry_key.as_deref().unwrap_or(&program.key));
    let keyed: Vec<(&InstalledApp, String)> = programs
        .iter()
        .filter_map(|app| installed_app_ps_key(app).map(|ps_key| (app, ps_key)))
        .collect();
    if keyed
        .iter()
        .any(|(_, ps_key)| canonical_key(ps_key) == wanted)
    {
        return (trace.clone(), Some(true));
    }

    let mut matches: Vec<&(&InstalledApp, String)> = keyed
        .iter()
        .filter(|(app, _)| same_text(Some(&app.name), Some(&program.name)))
        .collect();
    if matches.len() > 1 {
        if let Some(publisher) = program.publisher.as_deref().filter(|text| !text.is_empty()) {
            matches.retain(|(app, _)| same_text(app.publisher.as_deref(), Some(publisher)));
        }
    }
    if matches.len() != 1 {
        return (trace.clone(), Some(false));
    }
    let ps_key = matches[0].1.clone();
    if !is_ps_registry_key(&ps_key) {
        return (trace.clone(), Some(false));
    }
    let Some(hive_key) = to_hive_spelling(&ps_key) else {
        return (trace.clone(), Some(false));
    };
    let old_key = canonical_key(&program.key);
    let mut linked = trace.clone();
    if let Some(program) = &mut linked.program {
        program.registry_key = Some(ps_key);
        program.key = hive_key.clone();
    }
    for entry in &mut linked.registry {
        if entry.value_name.is_none() && canonical_key(&entry.path) == old_key {
            entry.path = hive_key.clone();
        }
    }
    (linked, Some(true))
}

pub fn trace_installed_here(
    registry_key: Option<&str>,
    program_name: Option<&str>,
    programs: &[InstalledApp],
) -> Option<bool> {
    let registry_key = registry_key.filter(|key| !key.is_empty());
    let program_name = program_name.filter(|name| !name.trim().is_empty());
    if registry_key.is_none() && program_name.is_none() {
        return None;
    }
    if programs.is_empty() {
        return None;
    }
    if let Some(key) = registry_key {
        let wanted = canonical_key(key);
        return Some(programs.iter().any(|app| {
            installed_app_registry_key(app)
                .map(|app_key| canonical_key(&app_key) == wanted)
                .unwrap_or(false)
        }));
    }
    let name = program_name.unwrap_or("");
    Some(
        programs
            .iter()
            .any(|app| same_text(Some(&app.name), Some(name))),
    )
}

/* ----------------------------------------------------------- fingerprints */

fn sha256_hex(bytes: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (bytes.len() as u64).wrapping_mul(8);
    let mut data = bytes.to_vec();
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in data.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in w.iter_mut().take(16).enumerate() {
            *word = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut a = h[0];
        let mut b = h[1];
        let mut c = h[2];
        let mut d = h[3];
        let mut e = h[4];
        let mut f = h[5];
        let mut g = h[6];
        let mut hh = h[7];
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = String::with_capacity(64);
    for word in h {
        out.push_str(&format!("{word:08x}"));
    }
    out
}

pub fn trace_fingerprint(trace: &InstallTrace) -> String {
    let program_key = trace
        .program
        .as_ref()
        .map(|program| canonical_key(&program.key))
        .filter(|key| !key.is_empty());
    let lower = |value: Option<&str>| value.unwrap_or("").to_lowercase();
    let mut lines: Vec<String> = Vec::new();
    match &trace.program {
        Some(program) => lines.push(format!(
            "program|{}|{}|{}",
            program.name.to_lowercase().trim(),
            lower(program.publisher.as_deref()).trim(),
            lower(program.version.as_deref()).trim()
        )),
        None => lines.push("program|null".to_string()),
    }
    let mut files: Vec<String> = trace
        .files
        .iter()
        .map(|file| {
            format!(
                "{}|{}",
                file.path.to_lowercase(),
                if file.is_directory { "d" } else { "f" }
            )
        })
        .collect();
    files.sort();
    lines.extend(files.into_iter().map(|line| format!("file|{line}")));
    let mut registry: Vec<String> = trace
        .registry
        .iter()
        .filter(|entry| {
            !(entry.value_name.is_none()
                && program_key
                    .as_ref()
                    .is_some_and(|key| canonical_key(&entry.path) == *key))
        })
        .map(|entry| {
            format!(
                "{}|{}",
                canonical_key(&entry.path),
                entry
                    .value_name
                    .as_deref()
                    .map(|name| name.to_lowercase())
                    .unwrap_or_default()
            )
        })
        .collect();
    registry.sort();
    lines.extend(registry.into_iter().map(|line| format!("reg|{line}")));
    let mut services: Vec<String> = trace
        .services
        .iter()
        .map(|service| service.name.to_lowercase())
        .collect();
    services.sort();
    lines.extend(services.into_iter().map(|line| format!("svc|{line}")));
    let mut tasks: Vec<String> = trace
        .tasks
        .iter()
        .map(|task| format!("{}{}", task.path.to_lowercase(), task.name.to_lowercase()))
        .collect();
    tasks.sort();
    lines.extend(tasks.into_iter().map(|line| format!("task|{line}")));
    sha256_hex(lines.join("\n").as_bytes())
}

/* ------------------------------------------------------------- validation */

fn is_control(ch: char) -> bool {
    ch <= '\u{001f}' || ch == '\u{007f}'
}

fn text_value(value: &Value, max: usize, allow_empty: bool) -> Option<String> {
    let text = value.as_str()?;
    if text.chars().count() > max || text.contains('\0') {
        return None;
    }
    if !allow_empty && text.is_empty() {
        return None;
    }
    Some(text.to_string())
}

fn nullable_text(raw: &Value, key: &str, max: usize) -> Option<Option<String>> {
    match raw.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(value) => text_value(value, max, false).map(Some),
    }
}

fn required_text(raw: &Value, key: &str, max: usize) -> Option<String> {
    text_value(raw.get(key)?, max, false)
}

fn count_value(value: &Value) -> Option<u64> {
    if let Some(number) = value.as_u64() {
        return Some(number);
    }
    let number = value.as_f64()?;
    if number.is_finite()
        && number >= 0.0
        && number <= 9_007_199_254_740_991.0
        && number.fract() == 0.0
    {
        Some(number as u64)
    } else {
        None
    }
}

fn list_value<'a>(value: &'a Value, max: usize) -> Option<&'a Vec<Value>> {
    let list = value.as_array()?;
    (list.len() <= max).then_some(list)
}

pub fn is_local_path(value: &str) -> bool {
    if value.chars().count() > MAX_PATH_CHARS {
        return false;
    }
    let bytes = value.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return false;
    }
    let rest = &value[3..];
    let rest = rest.strip_suffix('\\').unwrap_or(rest);
    if rest.is_empty()
        || rest.chars().any(is_control)
        || rest
            .chars()
            .any(|ch| matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '/'))
    {
        return false;
    }
    rest.split('\\')
        .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

pub fn is_registry_path(value: &str) -> bool {
    if value.chars().count() > MAX_PATH_CHARS || value.chars().any(is_control) {
        return false;
    }
    for prefix in ["HKEY_LOCAL_MACHINE\\", "HKEY_CURRENT_USER\\"] {
        if value
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
        {
            let Some(rest) = value.get(prefix.len()..) else {
                return false;
            };
            return !rest.is_empty() && !rest.starts_with('\\');
        }
    }
    false
}

fn is_ps_registry_key(value: &str) -> bool {
    if value.chars().count() > MAX_PATH_CHARS || value.chars().any(is_control) {
        return false;
    }
    for prefix in ["HKLM:\\", "HKCU:\\"] {
        if value
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
        {
            let Some(rest) = value.get(prefix.len()..) else {
                return false;
            };
            return !rest.is_empty() && !rest.starts_with('\\');
        }
    }
    false
}

fn sanitize_program(raw: &Value) -> Option<Option<TraceProgram>> {
    if raw.is_null() {
        return Some(None);
    }
    let object = raw.as_object()?;
    let key = object.get("key")?.as_str()?;
    if !is_registry_path(key) {
        return None;
    }
    let registry_key = match object.get("registryKey") {
        None | Some(Value::Null) => None,
        Some(value) => Some(text_value(value, MAX_PATH_CHARS, false)?),
    };
    if let Some(registry_key) = &registry_key {
        if !is_ps_registry_key(registry_key) {
            return None;
        }
    }
    Some(Some(TraceProgram {
        name: required_text(raw, "name", MAX_TEXT_CHARS)?,
        publisher: nullable_text(raw, "publisher", MAX_TEXT_CHARS)?,
        version: nullable_text(raw, "version", MAX_TEXT_CHARS)?,
        install_location: nullable_text(raw, "installLocation", MAX_PATH_CHARS)?,
        uninstall_string: nullable_text(raw, "uninstallString", MAX_COMMAND_CHARS)?,
        key: key.to_string(),
        registry_key,
    }))
}

fn sanitize_file(raw: &Value) -> Option<TraceFileEntry> {
    let object = raw.as_object()?;
    let path = object.get("path")?.as_str()?;
    if !is_local_path(path) {
        return None;
    }
    let is_directory = object.get("isDirectory")?.as_bool()?;
    let size_bytes = match object.get("sizeBytes")? {
        Value::Null => None,
        value => Some(count_value(value)?),
    };
    Some(TraceFileEntry {
        path: path.to_string(),
        is_directory,
        size_bytes,
    })
}

fn sanitize_registry(raw: &Value) -> Option<TraceRegistryEntry> {
    let object = raw.as_object()?;
    let path = object.get("path")?.as_str()?;
    if !is_registry_path(path) {
        return None;
    }
    let value_name = match object.get("valueName") {
        None => None,
        Some(Value::Null) => return None,
        Some(value) => Some(text_value(value, MAX_TEXT_CHARS, true)?),
    };
    Some(TraceRegistryEntry {
        path: path.to_string(),
        value_name,
    })
}

fn sanitize_service(raw: &Value) -> Option<TraceService> {
    let object = raw.as_object()?;
    let name = text_value(object.get("name")?, MAX_TEXT_CHARS, false)?;
    let path_name = match object.get("pathName") {
        None | Some(Value::Null) => None,
        Some(value) => Some(text_value(value, MAX_COMMAND_CHARS, false)?),
    };
    Some(TraceService { name, path_name })
}

fn sanitize_task(raw: &Value) -> Option<TraceTask> {
    let object = raw.as_object()?;
    let path = text_value(object.get("path")?, MAX_PATH_CHARS, false)?;
    if !path.starts_with('\\') {
        return None;
    }
    Some(TraceTask {
        name: text_value(object.get("name")?, MAX_TEXT_CHARS, false)?,
        path,
    })
}

/// One trace rebuilt field by field from what the monitor writes. Null when
/// anything in it is not what this app would have written. The id and
/// importedAt are never taken from the input.
pub fn sanitize_trace(raw: &Value) -> Option<InstallTrace> {
    let object = raw.as_object()?;
    let version = count_value(object.get("version")?)?;
    if version != u64::from(TRACE_VERSION) {
        return None;
    }
    let partial = object.get("partial")?.as_bool()?;
    let program = sanitize_program(object.get("program")?)?;
    let also_installed = list_value(object.get("alsoInstalled")?, MAX_ALSO_INSTALLED)?
        .iter()
        .map(|value| text_value(value, MAX_TEXT_CHARS, false))
        .collect::<Option<Vec<_>>>()?;
    let files = list_value(object.get("files")?, MAX_FILES)?
        .iter()
        .map(sanitize_file)
        .collect::<Option<Vec<_>>>()?;
    let registry = list_value(object.get("registry")?, MAX_REGISTRY)?
        .iter()
        .map(sanitize_registry)
        .collect::<Option<Vec<_>>>()?;
    let services = list_value(object.get("services")?, MAX_SERVICES)?
        .iter()
        .map(sanitize_service)
        .collect::<Option<Vec<_>>>()?;
    let tasks = list_value(object.get("tasks")?, MAX_TASKS)?
        .iter()
        .map(sanitize_task)
        .collect::<Option<Vec<_>>>()?;
    Some(InstallTrace {
        id: String::new(),
        version: TRACE_VERSION,
        created_at: count_value(object.get("createdAt")?)?,
        duration_ms: count_value(object.get("durationMs")?)?,
        installer: required_text(raw, "installer", MAX_PATH_CHARS)?,
        program,
        also_installed,
        files,
        modified_file_count: count_value(object.get("modifiedFileCount")?)?,
        registry,
        services,
        tasks,
        partial,
        imported_at: None,
    })
}

pub fn parse_trace_file(content: &str) -> Result<Vec<Value>, TraceFileError> {
    if content.trim().is_empty() {
        return Err(TraceFileError::new("notTraceFile", "The file is empty."));
    }
    if content.len() as u64 > MAX_TRACE_FILE_BYTES {
        return Err(TraceFileError::new(
            "tooLarge",
            "The file is too large to be an install trace file.",
        ));
    }
    let text = content.strip_prefix('\u{feff}').unwrap_or(content);
    let parsed: Value = serde_json::from_str(text).map_err(|_| {
        TraceFileError::new(
            "notJson",
            "The file is not an install trace file (it is not JSON).",
        )
    })?;
    let object = parsed.as_object();
    if object
        .and_then(|object| object.get("format"))
        .and_then(Value::as_str)
        != Some(TRACE_FILE_FORMAT)
    {
        return Err(TraceFileError::new(
            "notTraceFile",
            "The file is not an install trace file.",
        ));
    }
    let version = object
        .and_then(|object| object.get("version"))
        .and_then(count_value);
    let Some(version) = version.filter(|version| *version >= 1) else {
        return Err(TraceFileError::new(
            "notTraceFile",
            "The file is not an install trace file.",
        ));
    };
    if version > u64::from(TRACE_FILE_VERSION) {
        return Err(TraceFileError::new(
            "newerVersion",
            "The file was written by a newer version. Update the app to import it.",
        ));
    }
    let traces = object
        .and_then(|object| object.get("traces"))
        .and_then(Value::as_array)
        .ok_or_else(|| {
            TraceFileError::new("notTraceFile", "The file is not an install trace file.")
        })?;
    if traces.len() > MAX_TRACES_PER_FILE {
        return Err(TraceFileError::new(
            "tooMany",
            format!("The file holds more than {MAX_TRACES_PER_FILE} install traces."),
        ));
    }
    Ok(traces.clone())
}

/* ---------------------------------------------------------- export, import */

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = year + i64::from(month <= 2);
    (year, month as u32, day as u32)
}

fn date_parts(ms: u64) -> (i64, u32, u32, u64, u64, u64, u64) {
    let millis = ms % 1000;
    let seconds = (ms / 1000) % 60;
    let minutes = (ms / 60_000) % 60;
    let hours = (ms / 3_600_000) % 24;
    let days = (ms / 86_400_000) as i64;
    let (year, month, day) = civil_from_days(days);
    (year, month, day, hours, minutes, seconds, millis)
}

pub fn iso_time(ms: u64) -> String {
    let (year, month, day, hours, minutes, seconds, millis) = date_parts(ms);
    format!("{year:04}-{month:02}-{day:02}T{hours:02}:{minutes:02}:{seconds:02}.{millis:03}Z")
}

pub fn trace_file_name(program_name: Option<&str>, date_ms: u64) -> String {
    let (year, month, day, ..) = date_parts(date_ms);
    let day = format!("{year:04}-{month:02}-{day:02}");
    let Some(program_name) = program_name else {
        return format!("rustex-install-traces-{day}{TRACE_FILE_EXTENSION}");
    };
    let mut safe = String::new();
    let mut pending_space = false;
    for ch in program_name.chars() {
        if ch.is_alphanumeric() || matches!(ch, '.' | '_' | '-') {
            if pending_space && !safe.is_empty() {
                safe.push(' ');
            }
            pending_space = false;
            safe.push(ch);
        } else if ch.is_whitespace() {
            pending_space = true;
        } else {
            pending_space = true;
        }
    }
    let safe: String = safe
        .trim()
        .trim_matches(|ch: char| ch == '.' || ch.is_whitespace())
        .chars()
        .take(80)
        .collect();
    if safe.is_empty() {
        return format!("rustex-install-trace-{day}{TRACE_FILE_EXTENSION}");
    }
    format!("rustex-install-trace-{safe}{TRACE_FILE_EXTENSION}")
}

/// The text of a `.prunetraces` file for one trace (`id`) or all of them.
/// Each trace is put through [`sanitize_trace`], so what is written is
/// exactly what can be read back. `None` for an id that names no trace.
pub fn build_trace_file(id: Option<&str>, date_ms: u64) -> Option<String> {
    build_trace_file_in(id, trace_root().as_deref(), date_ms)
}

pub fn build_trace_file_in(id: Option<&str>, root: Option<&Path>, date_ms: u64) -> Option<String> {
    let traces: Vec<InstallTrace> = match id {
        Some(id) => {
            if !is_trace_id(id) {
                return None;
            }
            let trace = get_trace_in(root?, id)?;
            vec![trace]
        }
        None => root.map(stored_traces_in).unwrap_or_default(),
    };
    let mut clean = Vec::new();
    for trace in traces {
        let Some(value) = serde_json::to_value(&trace).ok() else {
            continue;
        };
        let Some(sanitized) = sanitize_trace(&value) else {
            continue;
        };
        let Ok(mut exported) = serde_json::to_value(&sanitized) else {
            continue;
        };
        if let Some(object) = exported.as_object_mut() {
            object.remove("id");
        }
        clean.push(exported);
    }
    let header = serde_json::json!({
        "format": TRACE_FILE_FORMAT,
        "version": TRACE_FILE_VERSION,
        "exportedAt": iso_time(date_ms),
        "pruneVersion": env!("CARGO_PKG_VERSION"),
        "traces": clean,
    });
    serde_json::to_string(&header).ok()
}

pub fn import_trace_file(content: &str) -> Result<TraceImportSummary, TraceFileError> {
    import_trace_file_in(
        content,
        trace_root().as_deref(),
        Some(&crate::installed_apps()),
        now_ms(),
    )
}

pub fn import_trace_file_in(
    content: &str,
    root: Option<&Path>,
    programs: Option<&[InstalledApp]>,
    date_ms: u64,
) -> Result<TraceImportSummary, TraceFileError> {
    let root = root_or_default(root);
    let raw_traces = parse_trace_file(content)?;
    let stored: Vec<InstallTrace> = root
        .as_deref()
        .map(|root| {
            stored_traces_in(root)
                .iter()
                .filter_map(|trace| serde_json::to_value(trace).ok())
                .filter_map(|value| sanitize_trace(&value))
                .collect()
        })
        .unwrap_or_default();
    let mut seen: HashSet<String> = stored.iter().map(trace_fingerprint).collect();
    let mut summary = TraceImportSummary {
        imported: 0,
        skipped: 0,
        rejected: 0,
        not_installed: programs.map(|_| 0),
    };
    for raw in raw_traces {
        let Some(clean) = sanitize_trace(&raw) else {
            summary.rejected += 1;
            continue;
        };
        let fingerprint = trace_fingerprint(&clean);
        if !seen.insert(fingerprint) {
            summary.skipped += 1;
            continue;
        }
        let (mut trace, installed) = match programs {
            Some(programs) => relink_trace(&clean, programs),
            None => (clean, None),
        };
        let Some(root) = root.as_deref() else {
            return Err(TraceFileError::new(
                "importFailed",
                "There is no local data directory to save traces into.",
            ));
        };
        let mut id = new_trace_id();
        while root.join(format!("{id}.json")).exists() {
            id = new_trace_id();
        }
        trace.id = id;
        trace.imported_at = Some(date_ms);
        save_trace_in(root, &trace).map_err(|error| {
            TraceFileError::new(
                "importFailed",
                format!("The trace could not be saved: {error}"),
            )
        })?;
        summary.imported += 1;
        if installed == Some(false) {
            if let Some(not_installed) = &mut summary.not_installed {
                *not_installed += 1;
            }
        }
    }
    Ok(summary)
}

/* --------------------------------------------------------------- findings */

/// Converts a trace registry path to the spelling the leftover scanner and
/// registry removal use: `HKLM\...` / `HKCU\...`.
pub fn scanner_registry_path(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("HKEY_LOCAL_MACHINE\\").or_else(|| {
        path.get(.."HKEY_LOCAL_MACHINE\\".len())
            .filter(|head| head.eq_ignore_ascii_case("HKEY_LOCAL_MACHINE\\"))
            .and_then(|_| path.get("HKEY_LOCAL_MACHINE\\".len()..))
    }) {
        format!("HKLM\\{rest}")
    } else if let Some(rest) = path.strip_prefix("HKEY_CURRENT_USER\\").or_else(|| {
        path.get(.."HKEY_CURRENT_USER\\".len())
            .filter(|head| head.eq_ignore_ascii_case("HKEY_CURRENT_USER\\"))
            .and_then(|_| path.get("HKEY_CURRENT_USER\\".len()..))
    }) {
        format!("HKCU\\{rest}")
    } else {
        path.to_string()
    }
}

fn split_hive(path: &str) -> Option<(bool, &str)> {
    for (prefix, machine) in [
        ("HKEY_LOCAL_MACHINE\\", true),
        ("HKEY_CURRENT_USER\\", false),
    ] {
        let head = path.get(..prefix.len())?;
        if head.eq_ignore_ascii_case(prefix) {
            let rest = path.get(prefix.len()..)?;
            if !rest.is_empty() {
                return Some((machine, rest));
            }
        }
    }
    None
}

#[cfg(windows)]
fn registry_exists(path: &str, value_name: Option<&str>) -> bool {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    let Some((machine, subkey)) = split_hive(path) else {
        return false;
    };
    let root = RegKey::predef(if machine {
        HKEY_LOCAL_MACHINE
    } else {
        HKEY_CURRENT_USER
    });
    let Ok(key) = root.open_subkey(subkey) else {
        return false;
    };
    match value_name.filter(|name| !name.is_empty()) {
        Some(name) => key.get_raw_value(name).is_ok(),
        None => true,
    }
}

#[cfg(not(windows))]
fn registry_exists(_path: &str, _value_name: Option<&str>) -> bool {
    false
}

fn tasks_root() -> PathBuf {
    let windows = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
    PathBuf::from(windows).join("System32").join("Tasks")
}

pub(crate) fn task_file_path(task: &TraceTask) -> Option<PathBuf> {
    if task.name.is_empty() || task.name.contains(['\\', '/']) || task.name.contains("..") {
        return None;
    }
    let mut path = tasks_root();
    for segment in task.path.split(['\\', '/']).filter(|part| !part.is_empty()) {
        if segment == "." || segment == ".." {
            return None;
        }
        path.push(segment);
    }
    path.push(&task.name);
    Some(path)
}

/// What a trace lists that is still on the machine.
pub fn load_trace_findings(trace: &InstallTrace) -> TraceFindings {
    let mut files = Vec::new();
    for entry in &trace.files {
        let path = Path::new(&entry.path);
        let Ok(metadata) = std::fs::metadata(path) else {
            continue;
        };
        let size_bytes = if metadata.is_dir() {
            crate::cleanup::dir_size(path)
        } else if entry.is_directory {
            0
        } else {
            entry.size_bytes.unwrap_or(0)
        };
        files.push(TraceFileFinding {
            path: entry.path.clone(),
            size_bytes,
        });
    }
    let registry = trace
        .registry
        .iter()
        .filter(|entry| registry_exists(&entry.path, entry.value_name.as_deref()))
        .cloned()
        .collect();
    let tasks = trace
        .tasks
        .iter()
        .filter(|task| task_file_path(task).is_some_and(|path| path.exists()))
        .cloned()
        .collect();
    let services = trace
        .services
        .iter()
        .filter(|service| {
            let path = format!(
                "HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services\\{}",
                service.name
            );
            registry_exists(&path, None)
        })
        .cloned()
        .collect();
    TraceFindings {
        files,
        registry,
        tasks,
        services,
        imported: trace.imported_at.is_some(),
    }
}

/// The findings of the trace linked to `app`, when one was recorded.
pub fn trace_findings_for_app(app: &InstalledApp) -> Option<TraceFindings> {
    let root = trace_root()?;
    let app_key = installed_app_registry_key(app);
    for trace in stored_traces_in(&root) {
        let Some(program) = &trace.program else {
            continue;
        };
        let matches = if let Some(app_key) = &app_key {
            let trace_key = program.registry_key.as_deref().unwrap_or(&program.key);
            canonical_key(trace_key) == canonical_key(app_key)
        } else {
            same_text(Some(&app.name), Some(&program.name))
        };
        if matches {
            return Some(load_trace_findings(&trace));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use dfe_core::InstallScope;
    use serde_json::json;

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "dfe-trace-test-{name}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn sample_trace() -> InstallTrace {
        InstallTrace {
            id: new_trace_id(),
            version: 1,
            created_at: 1_700_000_000_000,
            duration_ms: 25_000,
            installer: r"C:\Users\Me\Downloads\Acme-Setup.exe".to_string(),
            program: Some(TraceProgram {
                name: "Acme Tool".to_string(),
                publisher: Some("Acme Corp".to_string()),
                version: Some("1.2.3".to_string()),
                install_location: Some(r"C:\Program Files\Acme".to_string()),
                uninstall_string: Some(r#""C:\Program Files\Acme\uninstall.exe""#.to_string()),
                key: r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Acme".to_string(),
                registry_key: Some(r"HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Acme".to_string()),
            }),
            also_installed: vec!["Acme Helper".to_string()],
            files: vec![
                TraceFileEntry {
                    path: r"C:\Program Files\Acme".to_string(),
                    is_directory: true,
                    size_bytes: None,
                },
                TraceFileEntry {
                    path: r"C:\Program Files\Acme\app.exe".to_string(),
                    is_directory: false,
                    size_bytes: Some(42),
                },
            ],
            modified_file_count: 1,
            registry: vec![
                TraceRegistryEntry {
                    path: r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Acme".to_string(),
                    value_name: None,
                },
                TraceRegistryEntry {
                    path: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run".to_string(),
                    value_name: Some("Acme".to_string()),
                },
            ],
            services: vec![TraceService {
                name: "AcmeSvc".to_string(),
                path_name: Some(r#""C:\Program Files\Acme\svc.exe""#.to_string()),
            }],
            tasks: vec![TraceTask {
                name: "AcmeUpdate".to_string(),
                path: r"\Acme\".to_string(),
            }],
            partial: false,
            imported_at: None,
        }
    }

    fn app(name: &str, key: &str) -> InstalledApp {
        InstalledApp {
            id: key.to_string(),
            name: name.to_string(),
            version: None,
            publisher: Some("Acme Corp".to_string()),
            install_location: None,
            uninstall_string: None,
            quiet_uninstall_string: None,
            install_date: None,
            estimated_size: None,
            display_icon: None,
            scope: InstallScope::Machine,
        }
    }

    #[test]
    fn ids_and_canonical_keys_are_well_formed() {
        let id = new_trace_id();
        assert!(is_trace_id(&id));
        assert_eq!(id.len(), 16);
        assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(!is_trace_id("../outside"));
        assert!(!is_trace_id("ABCDEF0123456789"));
        assert_eq!(
            canonical_key(r"HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Acme"),
            canonical_key(
                r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Acme\"
            )
        );
    }

    #[test]
    fn local_paths_refuse_traversal_and_network_paths() {
        assert!(is_local_path(r"C:\Program Files\Acme"));
        assert!(is_local_path(r"D:\Apps\Traced"));
        assert!(!is_local_path(r"C:\"));
        assert!(!is_local_path(r"C:\Apps\..\Windows"));
        assert!(!is_local_path(r"\\server\share\file"));
        assert!(!is_local_path(r"C:\Apps/Other"));
        assert!(!is_local_path(r"relative\path"));
        assert!(!is_local_path("C:\\Apps\\bad\u{0001}name"));
    }

    #[test]
    fn parse_trace_file_rejects_wrong_headers_and_versions() {
        assert_eq!(parse_trace_file("   ").unwrap_err().code, "notTraceFile");
        assert_eq!(parse_trace_file("not json").unwrap_err().code, "notJson");
        let wrong = json!({ "format": "something-else", "version": 1, "traces": [] });
        assert_eq!(
            parse_trace_file(&wrong.to_string()).unwrap_err().code,
            "notTraceFile"
        );
        let newer = json!({ "format": TRACE_FILE_FORMAT, "version": 2, "traces": [] });
        assert_eq!(
            parse_trace_file(&newer.to_string()).unwrap_err().code,
            "newerVersion"
        );
        let many = json!({
            "format": TRACE_FILE_FORMAT,
            "version": 1,
            "traces": vec![Value::Null; MAX_TRACES_PER_FILE + 1],
        });
        assert_eq!(
            parse_trace_file(&many.to_string()).unwrap_err().code,
            "tooMany"
        );
    }

    #[test]
    fn sanitize_trace_rebuilds_only_known_fields() {
        let mut value = serde_json::to_value(sample_trace()).unwrap();
        value["id"] = json!("../../evil");
        value["extra"] = json!({"ignored": true});
        value.as_object_mut().unwrap().remove("importedAt");
        let clean = sanitize_trace(&value).unwrap();
        assert_eq!(clean.id, "");
        assert_eq!(clean.imported_at, None);
        assert_eq!(clean.program.as_ref().unwrap().name, "Acme Tool");
        assert_eq!(clean.files.len(), 2);
        assert_eq!(clean.registry[0].value_name, None);

        let mut bad = value.clone();
        bad["files"][0]["path"] = json!(r"C:\Apps\..\Windows");
        assert!(sanitize_trace(&bad).is_none());

        let mut bad = value.clone();
        bad["version"] = json!(2);
        assert!(sanitize_trace(&bad).is_none());

        let mut bad = value.clone();
        bad["program"]["key"] = json!("not a registry path");
        assert!(sanitize_trace(&bad).is_none());

        let mut bad = value.clone();
        bad["files"][1]["isDirectory"] = json!("no");
        assert!(sanitize_trace(&bad).is_none());
    }

    #[test]
    fn export_then_import_relinks_and_dedupes() {
        let root_a = temp_root("a");
        let root_b = temp_root("b");
        let trace = sample_trace();
        save_trace_in(&root_a, &trace).unwrap();
        let exported =
            build_trace_file_in(Some(&trace.id), Some(&root_a), 1_700_000_000_000).unwrap();
        let parsed: Value = serde_json::from_str(&exported).unwrap();
        assert_eq!(parsed["format"], TRACE_FILE_FORMAT);
        assert_eq!(parsed["version"], 1);
        assert!(parsed["traces"][0].get("id").is_none());

        let programs = vec![app(
            "Acme Tool",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Acme",
        )];
        let summary =
            import_trace_file_in(&exported, Some(&root_b), Some(&programs), 1_700_000_100_000)
                .unwrap();
        assert_eq!(summary.imported, 1);
        assert_eq!(summary.skipped, 0);
        assert_eq!(summary.rejected, 0);
        assert_eq!(summary.not_installed, Some(0));
        let stored = stored_traces_in(&root_b);
        assert_eq!(stored.len(), 1);
        assert_ne!(stored[0].id, trace.id);
        assert_eq!(stored[0].imported_at, Some(1_700_000_100_000));
        let linked = stored[0].program.as_ref().unwrap();
        assert_eq!(
            linked.key,
            r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Uninstall\Acme"
        );
        assert_eq!(
            stored[0].registry[0].path,
            r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Uninstall\Acme"
        );

        let again =
            import_trace_file_in(&exported, Some(&root_b), Some(&programs), 1_700_000_200_000)
                .unwrap();
        assert_eq!(again.imported, 0);
        assert_eq!(again.skipped, 1);
        let _ = std::fs::remove_dir_all(root_a);
        let _ = std::fs::remove_dir_all(root_b);
    }

    #[test]
    fn relink_matches_by_key_then_unique_name_and_publisher() {
        let trace = sample_trace();
        let matching_key = vec![app(
            "Different Name",
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Acme",
        )];
        let (linked, installed) = relink_trace(&trace, &matching_key);
        assert_eq!(installed, Some(true));
        assert_eq!(linked.program.unwrap().name, "Acme Tool");

        let by_name = vec![
            app("Other", r"HKCU\Software\Other"),
            app("Acme Tool", r"HKCU\Software\Acme"),
        ];
        let (linked, installed) = relink_trace(&trace, &by_name);
        assert_eq!(installed, Some(true));
        let linked_program = linked.program.as_ref().unwrap();
        assert_eq!(linked_program.key, r"HKEY_CURRENT_USER\Software\Acme");
        assert_eq!(
            linked_program.registry_key.as_deref(),
            Some(r"HKCU:\Software\Acme")
        );
        assert_eq!(linked.registry[0].path, r"HKEY_CURRENT_USER\Software\Acme");

        let ambiguous = vec![
            app("Acme Tool", r"HKCU\Software\Acme1"),
            app("Acme Tool", r"HKCU\Software\Acme2"),
        ];
        let (_, installed) = relink_trace(&trace, &ambiguous);
        assert_eq!(installed, Some(false));

        let portable = InstallTrace {
            program: None,
            ..trace
        };
        let (_, installed) = relink_trace(&portable, &by_name);
        assert_eq!(installed, None);
    }

    #[test]
    fn fingerprint_ignores_id_time_and_relinked_key() {
        let trace = sample_trace();
        let mut other = trace.clone();
        other.id = new_trace_id();
        other.created_at += 1000;
        assert_eq!(trace_fingerprint(&trace), trace_fingerprint(&other));
        let mut relinked = trace.clone();
        relinked.program.as_mut().unwrap().key = r"HKCU\Software\Acme".to_string();
        relinked.registry[0].path = r"HKEY_CURRENT_USER\Software\Acme".to_string();
        assert_eq!(trace_fingerprint(&trace), trace_fingerprint(&relinked));
    }

    #[test]
    fn malformed_traces_are_rejected_individually() {
        let root = temp_root("reject");
        let value = serde_json::to_value(sample_trace()).unwrap();
        let mut bad = value.clone();
        bad["files"][0]["path"] = json!(r"C:\..\evil");
        let file = json!({
            "format": TRACE_FILE_FORMAT,
            "version": 1,
            "exportedAt": "x",
            "pruneVersion": "test",
            "traces": [value, bad],
        });
        let summary = import_trace_file_in(&file.to_string(), Some(&root), Some(&[]), 1).unwrap();
        assert_eq!(summary.imported, 1);
        assert_eq!(summary.rejected, 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn task_paths_stay_under_the_tasks_folder() {
        let task = TraceTask {
            name: "Update".to_string(),
            path: r"\Acme\Sub\".to_string(),
        };
        let path = task_file_path(&task).unwrap();
        assert!(path.ends_with(Path::new("Tasks").join("Acme").join("Sub").join("Update")));
        let bad = TraceTask {
            name: "..\\evil".to_string(),
            path: "\\".to_string(),
        };
        assert!(task_file_path(&bad).is_none());
    }
}
