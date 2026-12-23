//! Icons for package rows that do not come from the uninstall registry:
//! Microsoft Store / AppX packages and browser extensions. Their icons are
//! ordinary image files inside the package folder, so this is file reading
//! and raster decoding, not Win32 icon extraction.

use std::path::Path;

use serde_json::Value;

use crate::icons::IconImage;

/// The row renders at 20 px, so a 64 px bitmap is crisp up to 300% scaling
/// and small enough that a few hundred of them stay a few megabytes.
pub const MAX_EDGE: u32 = 64;

/// An icon this large is not an icon; refusing it keeps one odd package from
/// inflating everything.
pub const MAX_ICON_BYTES: u64 = 256 * 1024;

/// Decodes an image file to straight RGBA, no larger than [`MAX_EDGE`].
pub fn decode_raster(path: &Path) -> Option<IconImage> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_ICON_BYTES {
        return None;
    }
    decode_bytes(&bytes)
}

/// Decodes encoded image bytes with the `image` crate and scales them down.
pub fn decode_bytes(bytes: &[u8]) -> Option<IconImage> {
    let image = image::load_from_memory(bytes).ok()?;
    let (width, height) = (image.width(), image.height());
    if width == 0 || height == 0 || width > 8192 || height > 8192 {
        return None;
    }
    let image = if width.max(height) > MAX_EDGE {
        image.resize(MAX_EDGE, MAX_EDGE, image::imageops::FilterType::Lanczos3)
    } else {
        image
    };
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    Some(IconImage {
        width,
        height,
        rgba: rgba.into_raw(),
    })
}

/// A file as the icon of a row, by what it is.
fn read_icon(path: &Path) -> Option<IconImage> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    if !matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico"
    ) {
        return None;
    }
    let size = std::fs::metadata(path).ok()?.len();
    if size == 0 || size > MAX_ICON_BYTES {
        return None;
    }
    decode_raster(path)
}

/// The best available file for a declared Store logo. A manifest names
/// `Assets\PaintAppList.png`, and that exact file frequently does not exist:
/// Windows ships only the scaled and target-size variants beside it, so the
/// declared name is a stem to match against. `unplated` drops the coloured
/// tile behind the glyph, which suits a list row.
pub fn pick_logo_file(declared: &str, available: &[String]) -> Option<String> {
    if declared.is_empty() || available.is_empty() {
        return None;
    }
    let wanted = declared.rsplit(['\\', '/']).next().unwrap_or(declared);
    if let Some(exact) = available
        .iter()
        .find(|name| name.eq_ignore_ascii_case(wanted))
    {
        return Some(exact.clone());
    }
    let stem = match wanted.rfind('.') {
        Some(dot) if dot > 0 => &wanted[..dot],
        _ => wanted,
    }
    .to_lowercase();
    let prefix = format!("{stem}.");
    let variants: Vec<&String> = available
        .iter()
        .filter(|name| name.to_lowercase().starts_with(&prefix))
        .collect();
    for qualifier in [
        "targetsize-32",
        "targetsize-48",
        "targetsize-24",
        "targetsize-16",
        "scale-100",
        "scale-200",
    ] {
        let has = |name: &&String, extra: bool| {
            let lower = name.to_lowercase();
            lower.contains(qualifier) && (!extra || lower.contains("unplated"))
        };
        if let Some(found) = variants
            .iter()
            .find(|name| has(name, true))
            .or_else(|| variants.iter().find(|name| has(name, false)))
        {
            return Some((*found).clone());
        }
    }
    variants.first().map(|name| (*name).clone())
}

/// An extension's icon from its manifest `icons` map (keyed by pixel size as
/// strings): the size closest to 48, and on a tie the LARGER, because 64
/// scales down to a 20 px row cleanly and 32 scaled up does not.
pub fn pick_extension_icon(icons: &Value) -> Option<String> {
    let mut sizes: Vec<(f64, &str)> = icons
        .as_object()?
        .iter()
        .filter_map(|(key, value)| {
            let size = key.trim().parse::<f64>().ok().filter(|n| n.is_finite())?;
            Some((size, value.as_str().filter(|path| !path.is_empty())?))
        })
        .collect();
    sizes.sort_by(|a, b| {
        (a.0 - 48.0)
            .abs()
            .total_cmp(&(b.0 - 48.0).abs())
            .then(b.0.total_cmp(&a.0))
    });
    sizes.first().map(|(_, path)| (*path).to_owned())
}

/// The declared logo in an `AppxManifest.xml`: `Square44x44Logo="..."`, else
/// `<Logo>...</Logo>`. Read with string search rather than an XML parser: the
/// only thing wanted is one attribute. Ported from 3.x's two regexes, so a
/// single-quoted attribute is not a logo, and an occurrence that does not fit
/// the pattern is skipped for the next one rather than ending the search.
pub fn declared_store_logo(xml: &str) -> Option<String> {
    let lower = xml.to_ascii_lowercase();
    let attribute = "square44x44logo";
    let mut from = 0;
    while let Some(found) = lower[from..].find(attribute) {
        let after = from + found + attribute.len();
        from = after;
        let Some(rest) = xml[after..].trim_start().strip_prefix('=') else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix('"') else {
            continue;
        };
        if let Some(value) = rest
            .split('"')
            .next()
            .filter(|value| !value.is_empty() && rest.len() > value.len())
        {
            return Some(value.to_owned());
        }
    }
    let mut from = 0;
    while let Some(found) = lower[from..].find("<logo>") {
        let start = from + found + "<logo>".len();
        from = start;
        let value = &xml[start..start + xml[start..].find('<').unwrap_or(xml.len() - start)];
        if !value.is_empty() && lower[start + value.len()..].starts_with("</logo>") {
            return Some(value.to_owned());
        }
    }
    None
}

/// Reads the Store icon named by the package manifest in `install_location`.
pub fn store_icon(install_location: &str) -> Option<IconImage> {
    let xml = String::from_utf8_lossy(
        &std::fs::read(Path::new(install_location).join("AppxManifest.xml")).ok()?,
    )
    .into_owned();
    let declared = declared_store_logo(&xml)?;
    let relative = declared.replace('/', "\\");
    let folder = Path::new(install_location).join(
        Path::new(&relative)
            .parent()
            .unwrap_or_else(|| Path::new("")),
    );
    let names: Vec<String> = std::fs::read_dir(&folder)
        .ok()?
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    read_icon(&folder.join(pick_logo_file(&declared, &names)?))
}

/// `install_location` is the extension's id folder; the manifest lives one
/// level down, in the version folder. The newest-looking folder is tried first.
pub fn extension_icon(install_location: &str) -> Option<IconImage> {
    let mut versions: Vec<_> = std::fs::read_dir(install_location)
        .ok()?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .collect();
    versions.reverse();
    for version in versions {
        let root = version.path();
        let Some(manifest) = std::fs::read(root.join("manifest.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        else {
            continue;
        };
        let relative = pick_extension_icon(&manifest["icons"])
            .or_else(|| pick_extension_icon(&manifest["browser_action"]["default_icon"]))
            .or_else(|| pick_extension_icon(&manifest["action"]["default_icon"]));
        if let Some(icon) = relative
            .and_then(|relative| read_icon(&root.join(relative.trim_start_matches(['/', '\\']))))
        {
            return Some(icon);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{declared_store_logo, pick_extension_icon, pick_logo_file};
    use serde_json::json;

    #[test]
    fn store_logo_attribute_is_read_from_the_manifest() {
        let xml = r#"<Package><Properties><Logo>Assets\Logo.png</Logo></Properties>
            <Applications><Application><uap:VisualElements Square44x44Logo="Assets\AppList.png" /></Application></Applications></Package>"#;
        assert_eq!(
            declared_store_logo(xml).as_deref(),
            Some(r"Assets\AppList.png")
        );
        let fallback =
            r#"<Package><Properties><Logo>Assets/Logo.png</Logo></Properties></Package>"#;
        assert_eq!(
            declared_store_logo(fallback).as_deref(),
            Some("Assets/Logo.png")
        );
        assert_eq!(declared_store_logo("<Package/>"), None);
    }

    #[test]
    fn scaled_logo_variants_are_matched_by_stem() {
        let available = vec![
            "AppList.scale-200.png".to_string(),
            "AppList.targetsize-32_altform-unplated.png".to_string(),
            "AppList.scale-100.png".to_string(),
        ];
        assert_eq!(
            pick_logo_file(r"Assets\AppList.png", &available).as_deref(),
            Some("AppList.targetsize-32_altform-unplated.png")
        );
        assert_eq!(
            pick_logo_file("AppList.png", &["AppList.png".to_string()]).as_deref(),
            Some("AppList.png")
        );
        assert_eq!(pick_logo_file("Missing.png", &available), None);
    }

    #[test]
    fn extension_icon_pick_prefers_the_size_closest_to_48() {
        let icons = json!({ "16": "a.png", "48": "b.png", "64": "c.png" });
        assert_eq!(pick_extension_icon(&icons), Some("b.png".to_string()));
        let icons = json!({ "32": "small.png", "128": "huge.png" });
        assert_eq!(pick_extension_icon(&icons), Some("small.png".to_string()));
        assert_eq!(pick_extension_icon(&json!("bad")), None);
    }
}
