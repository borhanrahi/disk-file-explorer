//! Real application icons for every installed program.
//!
//! Where an icon comes from, in descending order of how likely it is to be the
//! one a person would recognise: the `DisplayIcon` the vendor registered; the
//! real binary in `InstallLocation`; the uninstaller; Windows Installer's
//! `ProductIcon`; and for packaged rows, the Store/extension manifest logo.
//!
//! Everything here is synchronous and safe to run off the UI thread. Results
//! are cached on disk under `data_dir()/app-icons/`.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use dfe_core::InstalledApp;

use crate::package_icons;

/// Straight (not premultiplied) RGBA, row by row.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct IconImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// File types whose icon lives inside the file, so the shell's answer for the
/// TYPE is worth nothing: the shell's icon for ".exe" is one generic glyph.
/// A `.lnk` is NOT on it, so a shortcut whose own icon cannot be read falls
/// back to the shell's shortcut glyph.
const OWN_ICON_TYPES: [&str; 10] = [
    ".exe", ".dll", ".com", ".scr", ".cpl", ".ocx", ".ico", ".mun", ".msi", ".msp",
];

/// The extension a file-type icon can usefully be asked for, or `None`.
pub fn type_icon_extension(path: &str) -> Option<String> {
    let dot = path.rfind('.')?;
    let ext = &path[dot..];
    let valid = (2..=13).contains(&ext.len())
        && ext[1..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    let ext = ext.to_lowercase();
    (valid && !path[dot..].contains(['\\', '/']) && !OWN_ICON_TYPES.contains(&ext.as_str()))
        .then_some(ext)
}

/// `C:\ProgramData\Package Cache` is where WiX keeps the bootstrapper it was
/// installed from, one GUID-named folder per bundle.
pub fn is_bootstrapper_path(path: &str) -> bool {
    path.to_lowercase()
        .replace('/', "\\")
        .contains("\\package cache\\")
}

fn is_version_token(token: &str) -> bool {
    let body = token.strip_prefix('v').unwrap_or(token);
    !body.is_empty()
        && body
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

fn is_architecture_token(token: &str) -> bool {
    matches!(
        token,
        "x64" | "x86" | "amd64" | "arm64" | "win32" | "32-bit" | "64-bit"
    )
}

/// The product a name belongs to, with version and architecture removed. Only
/// used to ask one question: do the programs sharing a picture belong to one
/// product or several? ".NET" is dotted and is a product, so version-ness is
/// digits and dots only.
pub fn product_family(name: &str) -> String {
    let text = name.trim();
    if text.is_empty() {
        return String::new();
    }
    let without_suffix = before_dash_suffix(text);
    let stripped = strip_parentheses(without_suffix);
    let tokens: Vec<String> = stripped
        .to_lowercase()
        .split_whitespace()
        .flat_map(|token| match token.rsplit_once('-') {
            Some((head, arch)) if matches!(arch, "x64" | "x86" | "amd64" | "arm64" | "win32") => {
                vec![head.to_owned(), arch.to_owned()]
            }
            _ => vec![token.to_owned()],
        })
        .filter(|token| {
            !token.is_empty() && !is_version_token(token) && !is_architecture_token(token)
        })
        .collect();
    let family = tokens.join(" ");
    if family.is_empty() {
        text.to_lowercase()
    } else {
        family
    }
}

fn before_dash_suffix(text: &str) -> &str {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for index in 1..chars.len().saturating_sub(1) {
        if chars[index].1 == '-'
            && chars[index - 1].1.is_whitespace()
            && chars[index + 1].1.is_whitespace()
        {
            let mut first = index - 1;
            while first > 0 && chars[first - 1].1.is_whitespace() {
                first -= 1;
            }
            return &text[..chars[first].0];
        }
    }
    text
}

fn strip_parentheses(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('(') {
        let Some(close) = rest[open..].find(')') else {
            break;
        };
        out.push_str(&rest[..open]);
        out.push(' ');
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    out
}

/// One extracted picture of one program, for judging whether it identifies it.
pub struct IconEntry<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub path: &'a str,
    pub picture: u64,
}

/// The ids whose icon should be thrown away: programs sharing one byte-identical
/// installer glyph when they are not versions or architectures of one product.
/// Both signals must fire: the picture came from an installer (not the product's
/// own folder), and the programs sharing it belong to more than one family.
pub fn generic_icon_ids(entries: &[IconEntry]) -> HashSet<String> {
    let mut groups: HashMap<u64, Vec<&IconEntry>> = HashMap::new();
    for entry in entries {
        groups.entry(entry.picture).or_default().push(entry);
    }
    let mut rejected = HashSet::new();
    for members in groups.values().filter(|members| members.len() >= 2) {
        if !members
            .iter()
            .all(|member| is_bootstrapper_path(member.path))
        {
            continue;
        }
        let families: HashSet<String> = members
            .iter()
            .map(|member| product_family(member.name))
            .collect();
        if families.len() >= 2 {
            rejected.extend(members.iter().map(|member| member.id.to_owned()));
        }
    }
    rejected
}

pub fn parse_icon_source(display_icon: &str) -> Option<IconSource> {
    let mut value = display_icon.trim();
    if value.is_empty() {
        return None;
    }
    let mut index = 0;
    if let Some(comma) = value.rfind(',') {
        let tail = value[comma + 1..].trim();
        let digits = tail.strip_prefix('-').unwrap_or(tail);
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            index = tail.parse().unwrap_or(0);
            value = &value[..comma];
        }
    }
    let path = value.trim().trim_matches('"').trim();
    (!path.is_empty()).then(|| IconSource {
        path: path.to_owned(),
        index,
    })
}

/// A `ProductIcon` value, in `msiProductIcon.js`'s order: trim, strip one quote
/// at each end, THEN take the `,N` index off the end, then trim.
pub fn parse_product_icon(raw: &str) -> Option<IconSource> {
    let text = raw.trim();
    let text = text.strip_prefix('"').unwrap_or(text);
    let text = text.strip_suffix('"').unwrap_or(text);
    let mut path = text;
    let mut index = 0;
    if let Some(comma) = text.rfind(',') {
        let tail = text[comma + 1..].trim();
        let digits = tail.strip_prefix('-').unwrap_or(tail);
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            index = tail.parse().unwrap_or(0);
            path = &text[..comma];
        }
    }
    let path = path.trim();
    (!path.is_empty()).then(|| IconSource {
        path: path.to_owned(),
        index,
    })
}

/// The file and which icon in it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct IconSource {
    pub path: String,
    pub index: i32,
}

/// The executable of an `UninstallString`, and whether it is an MSI entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uninstaller {
    pub executable: Option<String>,
    pub is_msi: bool,
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `(^|[\\/])msiexec(\.exe)?\b`, case-insensitive, anywhere in `text`.
pub fn mentions_msiexec(text: &str) -> bool {
    let lower = text.to_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find("msiexec") {
        let start = from + at;
        let end = start + "msiexec".len();
        let before_ok =
            start == 0 || matches!(lower[..start].chars().next_back(), Some('\\' | '/'));
        let after_ok = !lower[end..].chars().next().is_some_and(is_word);
        if before_ok && after_ok {
            return true;
        }
        from = end;
    }
    false
}

/// Pulls the executable out of an `UninstallString`.
pub fn parse_uninstaller_path(uninstall_string: &str) -> Uninstaller {
    let trimmed = uninstall_string.trim();
    if trimmed.is_empty() {
        return Uninstaller {
            executable: None,
            is_msi: false,
        };
    }
    let executable = if let Some(rest) = trimmed.strip_prefix('"') {
        rest.split('"').next().unwrap_or("").to_owned()
    } else {
        let chars: Vec<(usize, char)> = trimmed.char_indices().collect();
        let cut = chars
            .windows(2)
            .find(|window| window[0].1.is_whitespace() && matches!(window[1].1, '/' | '-'))
            .map(|window| window[0].0);
        cut.map_or(trimmed, |index| &trimmed[..index]).to_owned()
    };
    let executable = executable.trim().to_owned();
    let is_msi = mentions_msiexec(&executable);
    Uninstaller {
        executable: (!executable.is_empty()).then_some(executable),
        is_msi,
    }
}

/// `C:\x` or `\\server\share`: a path to look for, not a command Windows
/// resolves through PATH.
pub fn is_absolute_path(executable: &str) -> bool {
    let bytes = executable.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/'))
        || executable.starts_with("\\\\")
}

/// The MSI product code in an msiexec uninstall string, upper-cased.
pub fn product_code_from(uninstall_string: &str) -> Option<String> {
    if !mentions_msiexec(uninstall_string) {
        return None;
    }
    let bytes = uninstall_string.as_bytes();
    let shape = [8, 4, 4, 4, 12];
    for start in (0..bytes.len()).filter(|&index| bytes[index] == b'{') {
        let mut at = start + 1;
        let mut ok = true;
        for (n, len) in shape.iter().enumerate() {
            if n > 0 {
                if bytes.get(at) != Some(&b'-') {
                    ok = false;
                    break;
                }
                at += 1;
            }
            if !(at + len <= bytes.len() && bytes[at..at + len].iter().all(u8::is_ascii_hexdigit)) {
                ok = false;
                break;
            }
            at += len;
        }
        if ok && bytes.get(at) == Some(&b'}') {
            return Some(uninstall_string[start..=at].to_ascii_uppercase());
        }
    }
    None
}

/// A product code in the form Windows Installer keys its registry by: the
/// first three groups reversed whole, the last two reversed in pairs.
pub fn pack_product_code(code: &str) -> Option<String> {
    let trimmed = code.trim();
    let inner = trimmed.strip_prefix('{')?.strip_suffix('}')?;
    let groups: Vec<&str> = inner.split('-').collect();
    let shape = [8, 4, 4, 4, 12];
    if groups.len() != 5
        || groups
            .iter()
            .zip(shape)
            .any(|(group, len)| group.len() != len || !group.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return None;
    }
    let up: Vec<String> = groups
        .iter()
        .map(|group| group.to_ascii_uppercase())
        .collect();
    let rev = |text: &str| text.chars().rev().collect::<String>();
    let swap = |text: &str| {
        text.as_bytes()
            .chunks(2)
            .map(|pair| format!("{}{}", pair[1] as char, pair[0] as char))
            .collect::<String>()
    };
    Some(format!(
        "{}{}{}{}{}",
        rev(&up[0]),
        rev(&up[1]),
        rev(&up[2]),
        swap(&up[3]),
        swap(&up[4])
    ))
}

fn normalize_name(value: &str) -> String {
    let lower = value.to_lowercase();
    lower
        .strip_suffix(".exe")
        .unwrap_or(&lower)
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect()
}

const NOT_THE_APP: [&str; 16] = [
    "unins",
    "uninstall",
    "setup",
    "install",
    "update",
    "upgrade",
    "crashpad",
    "crashreporter",
    "vcredist",
    "dxsetup",
    "dotnet",
    "vc_redist",
    "helper",
    "node",
    "python",
    "7z",
];

const MAIN_EXE_DEPTH: usize = 4;
const MAIN_EXE_DIRECTORIES: usize = 120;

fn clean_path(text: &str) -> String {
    text.trim()
        .trim_matches('"')
        .trim_end_matches(['\\', '/'])
        .to_owned()
}

/// The executable an install directory is built around, so its icon can stand
/// for the program. An exact name match is the answer; otherwise the largest
/// plausible executable (never an uninstaller, setup or updater stub).
pub fn find_main_executable(install_location: &str, program_name: &str) -> Option<String> {
    let root = clean_path(install_location);
    if root.is_empty() {
        return None;
    }
    let target = normalize_name(program_name);
    let mut queue = std::collections::VecDeque::from([(root, 0usize)]);
    let mut visited = 0;
    let mut best: Option<(String, u64)> = None;
    while let Some((dir, depth)) = queue.pop_front() {
        if visited >= MAIN_EXE_DIRECTORIES {
            break;
        }
        visited += 1;
        let Ok(entries) = std::fs::read_dir(Path::new(&dir)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let full = format!("{}\\{}", dir.trim_end_matches('\\'), name);
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                if depth < MAIN_EXE_DEPTH {
                    queue.push_back((full, depth + 1));
                }
                continue;
            }
            let lower = name.to_lowercase();
            if !lower.ends_with(".exe") {
                continue;
            }
            if !target.is_empty() && normalize_name(&name) == target {
                return Some(full);
            }
            if NOT_THE_APP.iter().any(|prefix| lower.starts_with(prefix)) {
                continue;
            }
            let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
            if best.as_ref().is_none_or(|(_, best_size)| size > *best_size) {
                best = Some((full, size));
            }
        }
    }
    best.map(|(path, _)| path)
}

fn icon_source_for(app: &InstalledApp) -> Option<IconSource> {
    app.display_icon.as_deref().and_then(parse_icon_source)
}

fn icon_source_from_uninstaller(app: &InstalledApp) -> Option<IconSource> {
    let command = app
        .uninstall_string
        .as_deref()
        .or(app.quiet_uninstall_string.as_deref())?;
    let uninstaller = parse_uninstaller_path(command);
    let executable = uninstaller.executable?;
    (!uninstaller.is_msi && is_absolute_path(&executable)).then_some(IconSource {
        path: executable,
        index: 0,
    })
}

fn product_code_for_app(app: &InstalledApp) -> Option<String> {
    let command = app
        .uninstall_string
        .as_deref()
        .or(app.quiet_uninstall_string.as_deref())?;
    product_code_from(command)
}

/// Where each program's icon comes from, in the four-step order. `msi` maps a
/// product code to the file Windows Installer cached for it.
pub fn icon_source_ladder(
    app: &InstalledApp,
    msi: &HashMap<String, IconSource>,
) -> Option<IconSource> {
    icon_source_for(app)
        .or_else(|| {
            let location = app.install_location.as_deref()?;
            find_main_executable(location, &app.name).map(|path| IconSource { path, index: 0 })
        })
        .or_else(|| icon_source_from_uninstaller(app))
        .or_else(|| {
            let code = product_code_for_app(app)?;
            msi.get(&code).cloned()
        })
}

/// The icon Windows Installer registered for each MSI product, from
/// `HKLM\SOFTWARE\Classes\Installer\Products\<packed code>\ProductIcon`.
#[cfg(windows)]
pub fn read_msi_product_icons(codes: &[String]) -> HashMap<String, IconSource> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};

    let mut found = HashMap::new();
    let root = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut seen = HashSet::new();
    for code in codes {
        if !seen.insert(code.clone()) {
            continue;
        }
        let Some(packed) = pack_product_code(code) else {
            continue;
        };
        let path = format!(r"SOFTWARE\Classes\Installer\Products\{packed}");
        let Ok(key) = root.open_subkey_with_flags(&path, KEY_READ) else {
            continue;
        };
        let Ok(raw) = key.get_value::<String, _>("ProductIcon") else {
            continue;
        };
        if let Some(source) =
            parse_product_icon(&raw).filter(|source| Path::new(&source.path).exists())
        {
            found.insert(code.clone(), source);
        }
    }
    found
}

#[cfg(not(windows))]
pub fn read_msi_product_icons(_codes: &[String]) -> HashMap<String, IconSource> {
    HashMap::new()
}

fn hash_picture(image: &IconImage) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    image.hash(&mut hasher);
    hasher.finish()
}

/* --------------------------------------------------------------- Windows */

/// The icon at `index` in `path` at 64x64, from an `.exe`, `.dll` or `.ico`
/// resource. A `.lnk` shortcut is resolved through the shell instead.
#[cfg(windows)]
pub fn extract_icon(path: &str, index: i32) -> Option<IconImage> {
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON, PrivateExtractIconsW};

    if !Path::new(path).exists() {
        return None;
    }
    let mut name = [0u16; 260];
    let wide: Vec<u16> = path.encode_utf16().collect();
    if wide.len() >= name.len() {
        return None;
    }
    name[..wide.len()].copy_from_slice(&wide);
    let mut icons = [HICON::default()];
    // SAFETY: `name` is NUL-terminated and `icons` holds the one handle asked for.
    let count = unsafe { PrivateExtractIconsW(&name, index, 64, 64, Some(&mut icons), None, 0) };
    if count > 0 && !icons[0].is_invalid() {
        let image = hicon_to_image(icons[0]);
        // SAFETY: the handle came from PrivateExtractIconsW.
        unsafe {
            let _ = DestroyIcon(icons[0]);
        }
        if let Some(image) = image {
            return Some(image);
        }
    }
    let lower = path.to_lowercase();
    if lower.ends_with(".lnk") || lower.ends_with(".url") || lower.ends_with(".exe") {
        return shell_path_icon(path);
    }
    None
}

#[cfg(windows)]
fn hicon_to_image(icon: windows::Win32::UI::WindowsAndMessaging::HICON) -> Option<IconImage> {
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC,
        GetDIBits, GetObjectW, HBITMAP, ReleaseDC,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};

    // SAFETY: the ICONINFO bitmaps are deleted, the device context released,
    // and every buffer is sized to the bitmap it receives.
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(icon, &mut info).ok()?;
        let result = (|| {
            let mut bitmap = BITMAP::default();
            if GetObjectW(
                info.hbmColor.into(),
                std::mem::size_of::<BITMAP>() as i32,
                Some(std::ptr::addr_of_mut!(bitmap).cast()),
            ) == 0
            {
                return None;
            }
            let (width, height) = (bitmap.bmWidth, bitmap.bmHeight);
            if width <= 0 || height <= 0 || width > 512 || height > 512 {
                return None;
            }
            let dc = GetDC(None);
            let read = |bitmap: HBITMAP| -> Vec<u8> {
                let mut header = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: width,
                        // Negative: top-down rows.
                        biHeight: -height,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
                let got = GetDIBits(
                    dc,
                    bitmap,
                    0,
                    height as u32,
                    Some(pixels.as_mut_ptr().cast()),
                    &mut header,
                    DIB_RGB_COLORS,
                );
                if got == 0 { Vec::new() } else { pixels }
            };
            let bgra = read(info.hbmColor);
            let mask = if info.hbmMask.is_invalid() {
                Vec::new()
            } else {
                read(info.hbmMask)
            };
            ReleaseDC(None, dc);
            let rgba = icon_pixels(bgra, &mask)?;
            Some(IconImage {
                width: width as u32,
                height: height as u32,
                rgba,
            })
        })();
        let _ = DeleteObject(info.hbmColor.into());
        if !info.hbmMask.is_invalid() {
            let _ = DeleteObject(info.hbmMask.into());
        }
        result
    }
}

/// An icon's colour bitmap (BGRA, as `GetDIBits` gives it) as RGBA, with an
/// icon from before alpha channels given its transparency from the mask.
pub fn icon_pixels(mut bgra: Vec<u8>, mask: &[u8]) -> Option<Vec<u8>> {
    if bgra.is_empty() || bgra.len() % 4 != 0 {
        return None;
    }
    if bgra.chunks_exact(4).all(|pixel| pixel[3] == 0) {
        if mask.len() < bgra.len() {
            return None;
        }
        for (pixel, mask_pixel) in bgra.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
            pixel[3] = if mask_pixel[0] == 0 { 255 } else { 0 };
        }
    }
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Some(bgra)
}

/// The shell's icon for a file TYPE (`SHGetFileInfo` with
/// `SHGFI_USEFILEATTRIBUTES` resolves from the name alone).
#[cfg(windows)]
pub fn file_type_icon(extension: &str) -> Option<IconImage> {
    let extension = extension.to_lowercase();
    if !is_type_extension(&extension) {
        return None;
    }
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::Shell::SHFILEINFOW;
    use windows::core::HSTRING;

    let mut info = SHFILEINFOW::default();
    // SAFETY: `info` is valid; the icon handle is destroyed; COM is uninitialized
    // only when this call did the initializing.
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let image = {
            static SHELL: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let _one_at_a_time = SHELL
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            shell_icon(
                &HSTRING::from(format!("file{extension}")),
                &mut info,
                windows::Win32::UI::Shell::SHGFI_ICON
                    | windows::Win32::UI::Shell::SHGFI_USEFILEATTRIBUTES,
            )
        };
        if initialized {
            CoUninitialize();
        }
        image
    }
}

#[cfg(windows)]
fn shell_path_icon(path: &str) -> Option<IconImage> {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::Shell::{SHFILEINFOW, SHGFI_ICON};
    use windows::core::HSTRING;

    let mut info = SHFILEINFOW::default();
    // SAFETY: as in `file_type_icon`; the shell call is serialized and COM lives
    // for the scope of the lookup.
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let image = {
            static SHELL: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let _one_at_a_time = SHELL
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            shell_icon(&HSTRING::from(path), &mut info, SHGFI_ICON)
        };
        if initialized {
            CoUninitialize();
        }
        image
    }
}

/// # Safety
/// Callers hold the shell lock.
#[cfg(windows)]
unsafe fn shell_icon(
    name: &windows::core::HSTRING,
    info: &mut windows::Win32::UI::Shell::SHFILEINFOW,
    flags: windows::Win32::UI::Shell::SHGFI_FLAGS,
) -> Option<IconImage> {
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
    use windows::Win32::UI::Shell::{SHFILEINFOW, SHGetFileInfoW};
    use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;

    // SAFETY: per the contract above; the icon handle is destroyed.
    unsafe {
        let result = SHGetFileInfoW(
            name,
            FILE_ATTRIBUTE_NORMAL,
            Some(info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            flags,
        );
        if result == 0 || info.hIcon.is_invalid() {
            return None;
        }
        let image = hicon_to_image(info.hIcon);
        let _ = DestroyIcon(info.hIcon);
        image
    }
}

#[cfg(windows)]
fn is_type_extension(extension: &str) -> bool {
    let Some(body) = extension.strip_prefix('.') else {
        return false;
    };
    (1..=12).contains(&body.len())
        && body
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        && body.bytes().any(|b| b.is_ascii_lowercase())
}

#[cfg(not(windows))]
pub fn extract_icon(_path: &str, _index: i32) -> Option<IconImage> {
    None
}

#[cfg(not(windows))]
pub fn file_type_icon(_extension: &str) -> Option<IconImage> {
    None
}

/* ------------------------------------------------------------ resolution */

#[derive(Clone)]
enum IconPlan {
    Source(IconSource),
    Store(String),
    Extension(String),
    None,
}

#[derive(Clone)]
struct CachedIcon {
    image: Option<IconImage>,
    path: Option<String>,
}

const CACHE_MAGIC: &[u8; 8] = b"DFEICON1";
const CACHE_FRESH_SECONDS: u64 = 30 * 24 * 60 * 60;
const CACHE_NEGATIVE_SECONDS: u64 = 24 * 60 * 60;

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn cache_key(app: &InstalledApp, plan: &IconPlan) -> String {
    let mut parts = vec![
        app.id.as_str(),
        app.name.as_str(),
        app.version.as_deref().unwrap_or(""),
        app.display_icon.as_deref().unwrap_or(""),
        app.install_location.as_deref().unwrap_or(""),
        app.uninstall_string.as_deref().unwrap_or(""),
        app.quiet_uninstall_string.as_deref().unwrap_or(""),
    ];
    let plan_text;
    parts.push(match plan {
        IconPlan::Source(source) => {
            plan_text = format!("{}#{}", source.path, source.index);
            plan_text.as_str()
        }
        IconPlan::Store(_) => "store",
        IconPlan::Extension(_) => "extension",
        IconPlan::None => "none",
    });
    let joined = parts.join("\u{1f}");
    format!("{:016x}.bin", fnv1a(joined.as_bytes()))
}

fn cache_load(dir: &Path, key: &str) -> Option<CachedIcon> {
    let path = dir.join(key);
    let metadata = std::fs::metadata(&path).ok()?;
    let len = metadata.len();
    if len == 0 || len > 2 * 1024 * 1024 {
        return None;
    }
    let age = metadata
        .modified()
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(u64::MAX);
    let bytes = std::fs::read(&path).ok()?;
    if bytes.len() < 8 + 4 + 4 + 1 || &bytes[..8] != CACHE_MAGIC {
        return None;
    }
    let mut at = 8usize;
    let width = u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?);
    at += 4;
    let height = u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?);
    at += 4;
    let flag = *bytes.get(at)?;
    at += 1;
    let source_path = if flag == 1 {
        let path_len = u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize;
        at += 4;
        let text = std::str::from_utf8(bytes.get(at..at.checked_add(path_len)?)?).ok()?;
        at += path_len;
        Some(text.to_owned())
    } else if flag == 0 {
        None
    } else {
        return None;
    };
    if width == 0 || height == 0 {
        if age > CACHE_NEGATIVE_SECONDS {
            return None;
        }
        let rest = &bytes[at..];
        if !rest.is_empty() {
            return None;
        }
        return Some(CachedIcon {
            image: None,
            path: source_path,
        });
    }
    if age > CACHE_FRESH_SECONDS || width > 512 || height > 512 {
        return None;
    }
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    let rest = bytes.get(at..)?;
    if rest.len() != expected {
        return None;
    }
    Some(CachedIcon {
        image: Some(IconImage {
            width,
            height,
            rgba: rest.to_vec(),
        }),
        path: source_path,
    })
}

fn cache_save(dir: &Path, key: &str, cached: &CachedIcon) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let (width, height, rgba) = match &cached.image {
        Some(image) => (image.width, image.height, image.rgba.as_slice()),
        None => (0, 0, &[][..]),
    };
    let mut bytes = Vec::with_capacity(8 + 4 + 4 + 1 + 4 + 64 + rgba.len());
    bytes.extend_from_slice(CACHE_MAGIC);
    bytes.extend_from_slice(&width.to_le_bytes());
    bytes.extend_from_slice(&height.to_le_bytes());
    match &cached.path {
        Some(path) => {
            bytes.push(1);
            let path_bytes = path.as_bytes();
            bytes.extend_from_slice(&(path_bytes.len() as u32).to_le_bytes());
            bytes.extend_from_slice(path_bytes);
        }
        None => bytes.push(0),
    }
    bytes.extend_from_slice(rgba);
    let target = dir.join(key);
    let temp = dir.join(format!("{key}.tmp-{}", std::process::id()));
    if std::fs::write(&temp, &bytes).is_ok() {
        if std::fs::rename(&temp, &target).is_err() {
            let _ = std::fs::remove_file(&temp);
        }
    } else {
        let _ = std::fs::remove_file(&temp);
    }
}

fn plan_for_app(app: &InstalledApp, msi: &HashMap<String, IconSource>) -> IconPlan {
    let location = app.install_location.as_deref().unwrap_or("").trim();
    if !location.is_empty() && Path::new(location).join("AppxManifest.xml").is_file() {
        return IconPlan::Store(location.to_owned());
    }
    if app.id.starts_with("extension:") && !location.is_empty() {
        return IconPlan::Extension(location.to_owned());
    }
    match icon_source_ladder(app, msi) {
        Some(source) => IconPlan::Source(source),
        None => IconPlan::None,
    }
}

/// Every installed program's icon, keyed by app id. A program with no icon is
/// simply absent and keeps its lettered tile.
///
/// Cached icons are loaded first; missing ones are extracted in parallel.
pub fn app_icons(apps: &[InstalledApp]) -> HashMap<String, IconImage> {
    use rayon::prelude::*;

    if apps.is_empty() {
        return HashMap::new();
    }
    let codes: Vec<String> = apps.iter().filter_map(product_code_for_app).collect();
    let msi = read_msi_product_icons(&codes);
    let cache_dir = crate::data_dir().map(|dir| dir.join("app-icons"));

    struct Slot {
        id: String,
        name: String,
        plan: IconPlan,
        key: String,
        image: Option<IconImage>,
        path: Option<String>,
    }

    let mut slots: Vec<Slot> = Vec::with_capacity(apps.len());
    let mut pending: Vec<usize> = Vec::new();
    for app in apps {
        let plan = plan_for_app(app, &msi);
        let key = cache_key(app, &plan);
        let cached = cache_dir.as_deref().and_then(|dir| cache_load(dir, &key));
        let (image, path) = match cached {
            Some(cached) => (cached.image, cached.path),
            None => {
                let path = match &plan {
                    IconPlan::Source(source) => Some(source.path.clone()),
                    _ => None,
                };
                pending.push(slots.len());
                (None, path)
            }
        };
        slots.push(Slot {
            id: app.id.clone(),
            name: app.name.clone(),
            plan,
            key,
            image,
            path,
        });
    }

    let extracted: Vec<(usize, Option<IconImage>)> = pending
        .par_iter()
        .map(|&index| {
            let slot = &slots[index];
            let image = match &slot.plan {
                IconPlan::Source(source) => extract_icon(&source.path, source.index),
                IconPlan::Store(location) => package_icons::store_icon(location),
                IconPlan::Extension(location) => package_icons::extension_icon(location),
                IconPlan::None => None,
            };
            (index, image)
        })
        .collect();
    for (index, image) in extracted {
        slots[index].image = image;
        if let Some(dir) = cache_dir.as_deref() {
            cache_save(
                dir,
                &slots[index].key,
                &CachedIcon {
                    image: slots[index].image.clone(),
                    path: slots[index].path.clone(),
                },
            );
        }
    }

    let entries: Vec<IconEntry> = slots
        .iter()
        .filter_map(|slot| {
            let image = slot.image.as_ref()?;
            let path = slot.path.as_deref().filter(|path| !path.is_empty())?;
            Some(IconEntry {
                id: &slot.id,
                name: &slot.name,
                path,
                picture: hash_picture(image),
            })
        })
        .collect();
    let rejected = generic_icon_ids(&entries);

    let mut type_cache: HashMap<String, Option<IconImage>> = HashMap::new();
    let mut icons = HashMap::new();
    for slot in slots {
        if let Some(image) = slot.image {
            if !rejected.contains(&slot.id) {
                icons.insert(slot.id, image);
                continue;
            }
        }
        let Some(path) = slot.path.as_deref() else {
            continue;
        };
        let Some(extension) = type_icon_extension(path) else {
            continue;
        };
        let image = type_cache
            .entry(extension.clone())
            .or_insert_with(|| file_type_icon(&extension))
            .clone();
        if let Some(image) = image {
            icons.insert(slot.id, image);
        }
    }
    icons
}

/// The cache directory used for icons, when the app has a data directory.
pub fn icon_cache_dir() -> Option<std::path::PathBuf> {
    crate::data_dir().map(|dir| dir.join("app-icons"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_icon_splits_trailing_index_only() {
        let source = parse_icon_source(r#""C:\Program Files\App\app.exe",-3"#).unwrap();
        assert_eq!(source.path, r"C:\Program Files\App\app.exe");
        assert_eq!(source.index, -3);
        let source = parse_icon_source(r"C:\Program Files\App, Inc\app.exe").unwrap();
        assert_eq!(source.path, r"C:\Program Files\App, Inc\app.exe");
        assert_eq!(source.index, 0);
        assert_eq!(parse_icon_source("  "), None);
    }

    #[test]
    fn uninstaller_path_and_msi_product_codes_are_parsed() {
        let parsed = parse_uninstaller_path(r#""C:\Program Files\Foo\unins000.exe" /S"#);
        assert_eq!(
            parsed.executable.as_deref(),
            Some(r"C:\Program Files\Foo\unins000.exe")
        );
        assert!(!parsed.is_msi);
        let msi = parse_uninstaller_path(
            r"C:\Windows\System32\msiexec.exe /I{11111111-2222-3333-4444-555555555555}",
        );
        assert!(msi.is_msi);
        assert!(mentions_msiexec(r"C:\Windows\System32\msiexec.exe /x"));
        assert!(!mentions_msiexec("msiexecutor.exe"));
        assert_eq!(
            product_code_from(r"msiexec /i {11111111-2222-3333-4444-555555555555}").as_deref(),
            Some("{11111111-2222-3333-4444-555555555555}")
        );
    }

    #[test]
    fn product_code_is_packed_the_way_installer_keys_it() {
        assert_eq!(
            pack_product_code("{11111111-2222-3333-4444-555555555555}").as_deref(),
            Some("11111111222233334444555555555555")
        );
        assert_eq!(
            pack_product_code("{ABCDEF01-2345-6789-ABCD-EF0123456789}").as_deref(),
            Some("10FEDCBA54329876BADCFE1032547698")
        );
        assert_eq!(pack_product_code("not-a-code"), None);
    }

    #[test]
    fn product_icon_uses_the_msi_comma_order() {
        let source = parse_product_icon(r#""C:\Windows\Installer\icon.ico,0""#).unwrap();
        assert_eq!(source.path, r"C:\Windows\Installer\icon.ico");
        assert_eq!(source.index, 0);
        let source = parse_product_icon(r#""C:\Windows\Installer\icon.ico",0"#).unwrap();
        assert_eq!(source.path, r#"C:\Windows\Installer\icon.ico""#);
        assert_eq!(source.index, 0);
    }

    #[test]
    fn product_family_strips_versions_and_architectures() {
        assert_eq!(product_family("Git 2.47.1 (x64)"), "git");
        assert_eq!(
            product_family("Visual C++ 2015-2022 Redistributable - x64 14.38"),
            "visual c++ 2015-2022 redistributable"
        );
        assert_eq!(
            product_family("Microsoft .NET Runtime - 8.0.0"),
            "microsoft .net runtime"
        );
    }

    #[test]
    fn shared_bootstrapper_glyphs_are_rejected_only_across_products() {
        let entries = vec![
            IconEntry {
                id: "a",
                name: "Visual C++ 2015 x64",
                path: r"C:\ProgramData\Package Cache\{abc}\vc_redist.exe",
                picture: 7,
            },
            IconEntry {
                id: "b",
                name: ".NET Runtime 8.0",
                path: r"C:\ProgramData\Package Cache\{def}\dotnet.exe",
                picture: 7,
            },
            IconEntry {
                id: "c",
                name: "Git 2.47 (x64)",
                path: r"C:\ProgramData\Package Cache\{abc}\git.exe",
                picture: 9,
            },
            IconEntry {
                id: "d",
                name: "Git 2.46 (x64)",
                path: r"C:\ProgramData\Package Cache\{xyz}\git.exe",
                picture: 9,
            },
        ];
        let rejected = generic_icon_ids(&entries);
        assert!(rejected.contains("a"));
        assert!(rejected.contains("b"));
        assert!(!rejected.contains("c"));
        assert!(!rejected.contains("d"));
    }

    #[test]
    fn type_extensions_skip_binaries_and_bad_names() {
        assert_eq!(
            type_icon_extension(r"C:\x\setup.cmd").as_deref(),
            Some(".cmd")
        );
        assert_eq!(type_icon_extension(r"C:\x\app.exe"), None);
        assert_eq!(type_icon_extension(r"C:\x\hosts"), None);
    }

    #[test]
    fn icon_pixels_uses_the_mask_when_alpha_is_empty() {
        // One white BGRA pixel with alpha 0, plus an opaque mask pixel.
        let rgba = icon_pixels(vec![255, 255, 255, 0], &[0, 0, 0, 255]).unwrap();
        assert_eq!(rgba, vec![255, 255, 255, 255]);
        let rgba = icon_pixels(vec![10, 20, 30, 255], &[]).unwrap();
        assert_eq!(rgba, vec![30, 20, 10, 255]);
        assert_eq!(icon_pixels(Vec::new(), &[]), None);
    }

    #[test]
    fn icon_ladder_prefers_display_icon_then_uninstaller() {
        let mut app = InstalledApp {
            id: "test".into(),
            name: "Test".into(),
            version: None,
            publisher: None,
            install_location: None,
            uninstall_string: Some(r#""C:\Apps\Test\unins000.exe" /S"#.into()),
            quiet_uninstall_string: None,
            install_date: None,
            estimated_size: None,
            display_icon: Some(r"C:\Apps\Test\test.exe,0".into()),
            scope: dfe_core::InstallScope::Machine,
        };
        let msi = HashMap::new();
        assert_eq!(
            icon_source_ladder(&app, &msi).unwrap().path,
            r"C:\Apps\Test\test.exe"
        );
        app.display_icon = None;
        assert_eq!(
            icon_source_ladder(&app, &msi).unwrap().path,
            r"C:\Apps\Test\unins000.exe"
        );
    }
}
