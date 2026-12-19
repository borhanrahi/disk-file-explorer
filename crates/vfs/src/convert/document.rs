//! Document conversions: text, Markdown, HTML, DOCX, PDF.
//!
//! PDF output is a small built-in writer (text pages and one picture per
//! page); PDF input renders its first page through the system PDF engine.
//! DOCX output is the minimal OOXML package Word accepts.

use std::io::{Read, Write};
use std::path::Path;

pub fn convert(source: &Path, target: &Path, target_ext: &str) -> Result<(), String> {
    let source_ext = extension(source);
    match (source_ext.as_str(), target_ext) {
        ("pdf", "png") => pdf_page_to_png(source, target),
        (_, "pdf") if is_picture(&source_ext) => picture_to_pdf(source, target),
        (_, "pdf") => text_to_pdf(&to_plain(source)?, target),
        (_, "docx") => text_to_docx(&to_plain(source)?, target),
        (_, "txt") => write_text(target, &to_plain(source)?),
        (_, "md") => write_text(target, &to_markdown(source)?),
        (_, "html") => write_text(target, &to_html(source)?),
        other => Err(format!("Unsupported document conversion: {other:?}")),
    }
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|extension| extension.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn is_picture(extension: &str) -> bool {
    matches!(
        extension,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "avif" | "tif" | "tiff"
    )
}

fn write_text(target: &Path, text: &str) -> Result<(), String> {
    std::fs::write(target, text).map_err(|error| format!("Could not write the document: {error}"))
}

// ---- Reading text out of anything ----

/// The plain text of a document, whatever it started as.
pub fn to_plain(source: &Path) -> Result<String, String> {
    match extension(source).as_str() {
        "docx" => docx_text(source),
        "pdf" => Err("Turning a PDF back into text is not supported yet".to_string()),
        extension if is_picture(extension) => {
            Err("A picture can only be converted to PDF".to_string())
        }
        "html" | "htm" => {
            let raw = read_text(source)?;
            Ok(strip_html(&raw))
        }
        "md" | "markdown" => {
            let raw = read_text(source)?;
            Ok(strip_markdown(&raw))
        }
        _ => read_text(source),
    }
}

fn read_text(source: &Path) -> Result<String, String> {
    std::fs::read_to_string(source).map_err(|error| format!("Could not read the document: {error}"))
}

fn docx_text(source: &Path) -> Result<String, String> {
    let file = std::fs::File::open(source).map_err(|error| error.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|error| error.to_string())?;
    let mut xml = String::new();
    zip.by_name("word/document.xml")
        .map_err(|_| "The DOCX has no document.xml".to_string())?
        .read_to_string(&mut xml)
        .map_err(|error| error.to_string())?;
    let xml = xml
        .replace("</w:p>", "\n")
        .replace("<w:br/>", "\n")
        .replace("<w:tab/>", "\t");
    Ok(decode_entities(&strip_tags(&xml)))
}

/// HTML to readable text: block tags become line breaks, the rest is dropped.
pub fn strip_html(html: &str) -> String {
    let mut cleaned = String::with_capacity(html.len());
    let lower = html.to_lowercase();
    let mut cursor = 0usize;
    // Drop script and style bodies entirely.
    while cursor < html.len() {
        let next_script = lower[cursor..]
            .find("<script")
            .map(|index| (cursor + index, "script"));
        let next_style = lower[cursor..]
            .find("<style")
            .map(|index| (cursor + index, "style"));
        let next = match (next_script, next_style) {
            (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let Some((start, tag)) = next else {
            cleaned.push_str(&html[cursor..]);
            break;
        };
        cleaned.push_str(&html[cursor..start]);
        let close = format!("</{tag}>");
        match lower[start..].find(&close) {
            Some(end) => cursor = start + end + close.len(),
            None => break,
        }
    }
    let mut with_breaks = String::with_capacity(cleaned.len());
    let mut rest = cleaned.as_str();
    loop {
        let Some(start) = rest.find('<') else {
            with_breaks.push_str(rest);
            break;
        };
        with_breaks.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('>') else {
            break;
        };
        let tag = rest[start + 1..start + end].to_lowercase();
        let name = tag
            .trim_start_matches('/')
            .split_whitespace()
            .next()
            .unwrap_or("");
        if matches!(
            name,
            "p" | "br"
                | "div"
                | "li"
                | "tr"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "section"
                | "article"
                | "header"
                | "footer"
                | "pre"
                | "blockquote"
                | "td"
                | "th"
        ) {
            with_breaks.push('\n');
        }
        rest = &rest[start + end + 1..];
    }
    let text = decode_entities(&with_breaks);
    let mut lines: Vec<String> = text.lines().map(|line| line.trim().to_string()).collect();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let mut collapsed: Vec<String> = Vec::new();
    for line in lines {
        if line.is_empty() && collapsed.last().is_some_and(String::is_empty) {
            continue;
        }
        collapsed.push(line);
    }
    collapsed.join("\n")
}

fn strip_tags(xml: &str) -> String {
    let mut output = String::with_capacity(xml.len());
    let mut in_tag = false;
    for character in xml.chars() {
        match character {
            '<' => in_tag = true,
            '>' => in_tag = false,
            other if !in_tag => output.push(other),
            _ => {}
        }
    }
    output
}

/// Markdown to readable text: markers go, the words stay.
pub fn strip_markdown(markdown: &str) -> String {
    let mut output = String::new();
    let mut in_code = false;
    for line in markdown.lines() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            output.push_str(line);
            output.push('\n');
            continue;
        }
        let mut line = line.trim_end().to_string();
        let trimmed = line.trim_start();
        let stripped = trimmed
            .trim_start_matches('#')
            .trim_start_matches('>')
            .trim_start()
            .trim_start_matches("- ")
            .trim_start_matches("* ");
        let stripped = numbered_item(stripped);
        line = stripped.to_string();
        if line.trim().chars().all(|character| character == '-') && !line.trim().is_empty() {
            continue;
        }
        for (from, to) in [("**", ""), ("__", ""), ("`", "")] {
            line = line.replace(from, to);
        }
        line = strip_links(&line);
        output.push_str(line.trim_end());
        output.push('\n');
    }
    output
}

/// `[label](url)` becomes `label`.
fn strip_links(text: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < characters.len() {
        if characters[index] == '[' {
            if let Some(close) = characters[index..].iter().position(|c| *c == ']') {
                let close = index + close;
                if characters.get(close + 1) == Some(&'(') {
                    if let Some(end) = characters[close..].iter().position(|c| *c == ')') {
                        let end = close + end;
                        out.extend(&characters[index + 1..close]);
                        index = end + 1;
                        continue;
                    }
                }
            }
        }
        out.push(characters[index]);
        index += 1;
    }
    out
}

fn numbered_item(line: &str) -> &str {
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && line[digits..].starts_with(". ") {
        &line[digits + 2..]
    } else {
        line
    }
}

pub fn decode_entities(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

// ---- Markdown and HTML output ----

fn to_markdown(source: &Path) -> Result<String, String> {
    match extension(source).as_str() {
        "md" | "markdown" => read_text(source),
        "html" | "htm" => Ok(strip_html(&read_text(source)?)),
        _ => Ok(to_plain(source)?),
    }
}

fn to_html(source: &Path) -> Result<String, String> {
    let plain = to_plain(source)?;
    let mut html =
        String::from("<!DOCTYPE html>\n<html>\n<head><meta charset=\"utf-8\"></head>\n<body>\n");
    for paragraph in plain.split("\n\n") {
        let paragraph = paragraph.trim();
        if paragraph.is_empty() {
            continue;
        }
        html.push_str("<p>");
        html.push_str(&escape_html(paragraph).replace('\n', "<br>\n"));
        html.push_str("</p>\n");
    }
    html.push_str("</body>\n</html>\n");
    Ok(html)
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

// ---- PDF ----

/// Width and height of an A4 page in points.
const PAGE_WIDTH: f64 = 595.0;
const PAGE_HEIGHT: f64 = 842.0;
const MARGIN: f64 = 56.0;
const FONT_SIZE: f64 = 9.5;
const LEADING: f64 = 13.0;

pub fn text_to_pdf(text: &str, target: &Path) -> Result<(), String> {
    let chars_per_line = ((PAGE_WIDTH - 2.0 * MARGIN) / (FONT_SIZE * 0.6)) as usize;
    let lines_per_page = ((PAGE_HEIGHT - 2.0 * MARGIN) / LEADING) as usize;
    let mut lines: Vec<String> = Vec::new();
    for raw in text.replace('\r', "").lines() {
        let raw = raw.replace('\t', "    ");
        let sanitized = sanitize_pdf_text(&raw);
        if sanitized.is_empty() {
            lines.push(String::new());
            continue;
        }
        for chunk in wrap(&sanitized, chars_per_line) {
            lines.push(chunk);
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    let pages: Vec<&[String]> = lines.chunks(lines_per_page.max(1)).collect();
    let mut pdf = Pdf::new();
    let pages_object = pdf.reserve();
    let font = pdf.add_dict(
        "<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>",
    );
    let mut kids = Vec::new();
    for page in pages {
        let mut content = String::from("BT\n");
        content.push_str(&format!("/F1 {FONT_SIZE} Tf\n"));
        content.push_str(&format!("{MARGIN} {} Td\n", PAGE_HEIGHT - MARGIN));
        for (index, line) in page.iter().enumerate() {
            if index > 0 {
                content.push_str(&format!("0 -{LEADING} Td\n"));
            }
            content.push_str(&format!("({}) Tj\n", escape_pdf(line)));
        }
        content.push_str("ET\n");
        let content_object = pdf.add_stream("", content.into_bytes());
        let page_object = pdf.add_dict(format!(
            "<< /Type /Page /Parent {pages_object} 0 R /MediaBox [0 0 {PAGE_WIDTH} {PAGE_HEIGHT}] /Resources << /Font << /F1 {font} 0 R >> >> /Contents {content_object} 0 R >>"
        ));
        kids.push(page_object);
    }
    pdf.fill(
        pages_object,
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.iter()
                .map(|kid| format!("{kid} 0 R"))
                .collect::<Vec<_>>()
                .join(" "),
            kids.len()
        ),
    );
    let catalog = pdf.add_dict(format!("<< /Type /Catalog /Pages {pages_object} 0 R >>"));
    pdf.finish(target, catalog)
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split(' ') {
        if current.is_empty() {
            current.push_str(word);
        } else if current.chars().count() + 1 + word.chars().count() <= width {
            current.push(' ');
            current.push_str(word);
        } else {
            lines.push(std::mem::take(&mut current));
            current.push_str(word);
        }
        while current.chars().count() > width {
            let split: String = current.chars().take(width).collect();
            let rest: String = current.chars().skip(width).collect();
            lines.push(split);
            current = rest;
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

fn sanitize_pdf_text(text: &str) -> String {
    text.chars()
        .map(|character| match character {
            '\n' | '\r' => ' ',
            ' '..='~' => character,
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'á' | 'à' | 'â' | 'ä' | 'å' => 'a',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            _ => '?',
        })
        .collect()
}

fn escape_pdf(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
}

pub fn picture_to_pdf(source: &Path, target: &Path) -> Result<(), String> {
    let bytes = std::fs::read(source).map_err(|error| error.to_string())?;
    let jpeg = source
        .extension()
        .map(|extension| {
            let extension = extension.to_string_lossy().to_lowercase();
            extension == "jpg" || extension == "jpeg"
        })
        .unwrap_or(false);
    let (width, height, color_space, filter, data) = if jpeg {
        let (width, height, components) =
            jpeg_info(&bytes).ok_or_else(|| "Could not read the JPEG size".to_string())?;
        let color_space = match components {
            1 => "/DeviceGray",
            4 => "/DeviceCMYK",
            _ => "/DeviceRGB",
        };
        (width, height, color_space, "/DCTDecode", bytes)
    } else {
        let image = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|error| error.to_string())?
            .decode()
            .map_err(|error| error.to_string())?;
        let rgb = image.to_rgb8();
        let (width, height) = rgb.dimensions();
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder
            .write_all(&rgb.into_raw())
            .map_err(|error| error.to_string())?;
        let compressed = encoder.finish().map_err(|error| error.to_string())?;
        (width, height, "/DeviceRGB", "/FlateDecode", compressed)
    };
    let mut pdf = Pdf::new();
    let pages_object = pdf.reserve();
    let image_object = pdf.add_stream(
        format!(
            "/Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace {color_space} /BitsPerComponent 8 /Filter {filter}"
        ),
        data,
    );
    let available_width = PAGE_WIDTH - 2.0 * MARGIN;
    let available_height = PAGE_HEIGHT - 2.0 * MARGIN;
    let scale = (available_width / f64::from(width))
        .min(available_height / f64::from(height))
        .min(1.0);
    let draw_width = f64::from(width) * scale;
    let draw_height = f64::from(height) * scale;
    let x = (PAGE_WIDTH - draw_width) / 2.0;
    let y = (PAGE_HEIGHT - draw_height) / 2.0;
    let content = format!("q\n{draw_width} 0 0 {draw_height} {x} {y} cm\n/Im0 Do\nQ\n");
    let content_object = pdf.add_stream("", content.into_bytes());
    let page_object = pdf.add_dict(format!(
        "<< /Type /Page /Parent {pages_object} 0 R /MediaBox [0 0 {PAGE_WIDTH} {PAGE_HEIGHT}] /Resources << /XObject << /Im0 {image_object} 0 R >> >> /Contents {content_object} 0 R >>"
    ));
    pdf.fill(
        pages_object,
        format!("<< /Type /Pages /Kids [{page_object} 0 R] /Count 1 >>"),
    );
    let catalog = pdf.add_dict(format!("<< /Type /Catalog /Pages {pages_object} 0 R >>"));
    pdf.finish(target, catalog)
}

/// `(width, height, components)` from a JPEG's SOF marker.
fn jpeg_info(data: &[u8]) -> Option<(u32, u32, u8)> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return None;
    }
    let mut index = 2;
    while index + 9 < data.len() {
        if data[index] != 0xFF {
            index += 1;
            continue;
        }
        let marker = data[index + 1];
        if (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            let height = u16::from_be_bytes([data[index + 5], data[index + 6]]) as u32;
            let width = u16::from_be_bytes([data[index + 7], data[index + 8]]) as u32;
            let components = data[index + 9];
            return Some((width, height, components));
        }
        let length = u16::from_be_bytes([data[index + 2], data[index + 3]]) as usize;
        index += 2 + length;
    }
    None
}

/// First PDF page as a PNG through the system PDF engine.
pub fn pdf_page_to_png(source: &Path, target: &Path) -> Result<(), String> {
    let page = crate::preview::render_pdf_page(source, 1, 4096)?;
    let image = image::RgbaImage::from_raw(page.image.width, page.image.height, page.image.rgba)
        .ok_or_else(|| "The rendered page was not a valid image".to_string())?;
    image
        .save_with_format(target, image::ImageFormat::Png)
        .map_err(|error| error.to_string())
}

// ---- DOCX ----

pub fn text_to_docx(text: &str, target: &Path) -> Result<(), String> {
    let file = std::fs::File::create(target).map_err(|error| error.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut document = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>",
    );
    for line in text.replace('\r', "").lines() {
        document.push_str("<w:p><w:r><w:t xml:space=\"preserve\">");
        document.push_str(&escape_xml(line));
        document.push_str("</w:t></w:r></w:p>");
    }
    document.push_str(
        "<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/></w:sectPr></w:body></w:document>",
    );
    let content_types = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/></Types>";
    let rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/></Relationships>";
    for (name, content) in [
        ("[Content_Types].xml", content_types),
        ("_rels/.rels", rels),
        ("word/document.xml", document.as_str()),
    ] {
        zip.start_file(name, options)
            .map_err(|error| error.to_string())?;
        zip.write_all(content.as_bytes())
            .map_err(|error| error.to_string())?;
    }
    zip.finish().map_err(|error| error.to_string())?;
    Ok(())
}

fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

// ---- The PDF writer ----

enum PdfObject {
    Dict(String),
    Stream { dict: String, data: Vec<u8> },
}

struct Pdf {
    objects: Vec<Option<PdfObject>>,
}

impl Pdf {
    fn new() -> Self {
        Self {
            objects: Vec::new(),
        }
    }

    /// An object number to fill later (for forward references).
    fn reserve(&mut self) -> usize {
        self.objects.push(None);
        self.objects.len()
    }

    fn fill(&mut self, number: usize, dict: String) {
        if let Some(slot) = self.objects.get_mut(number.saturating_sub(1)) {
            *slot = Some(PdfObject::Dict(dict));
        }
    }

    fn add_dict(&mut self, dict: impl Into<String>) -> usize {
        self.objects.push(Some(PdfObject::Dict(dict.into())));
        self.objects.len()
    }

    fn add_stream(&mut self, dict: impl Into<String>, data: Vec<u8>) -> usize {
        self.objects.push(Some(PdfObject::Stream {
            dict: dict.into(),
            data,
        }));
        self.objects.len()
    }

    fn finish(self, target: &Path, catalog: usize) -> Result<(), String> {
        let mut bytes: Vec<u8> = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut offsets = Vec::with_capacity(self.objects.len());
        for (index, object) in self.objects.iter().enumerate() {
            offsets.push(bytes.len());
            bytes.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
            match object {
                Some(PdfObject::Dict(dict)) => {
                    bytes.extend_from_slice(dict.as_bytes());
                    bytes.push(b'\n');
                }
                Some(PdfObject::Stream { dict, data }) => {
                    let head = if dict.is_empty() {
                        format!("<< /Length {} >>", data.len())
                    } else {
                        format!("<< {dict} /Length {} >>", data.len())
                    };
                    bytes.extend_from_slice(head.as_bytes());
                    bytes.extend_from_slice(b"\nstream\n");
                    bytes.extend_from_slice(data);
                    bytes.extend_from_slice(b"\nendstream\n");
                }
                None => bytes.extend_from_slice(b"null\n"),
            }
            bytes.extend_from_slice(b"endobj\n");
        }
        let xref = bytes.len();
        bytes.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", self.objects.len() + 1).as_bytes(),
        );
        for offset in offsets {
            bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        bytes.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root {catalog} 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                self.objects.len() + 1
            )
            .as_bytes(),
        );
        std::fs::write(target, bytes).map_err(|error| format!("Could not write the PDF: {error}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_to_pdf_writes_a_real_pdf() {
        let dir = std::env::temp_dir().join(format!("dfe-doc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("a.pdf");
        let text = "Hello (world)\n\nSecond paragraph with a much longer line that should wrap around the page width at least once because it keeps going and going and going for a while.";
        text_to_pdf(text, &out).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        assert!(bytes.starts_with(b"%PDF-1.4"));
        assert!(bytes.ends_with(b"%%EOF\n"));
        assert!(String::from_utf8_lossy(&bytes).contains("/Type /Catalog"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn docx_round_trip_extracts_the_text() {
        let dir = std::env::temp_dir().join(format!("dfe-docx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("a.docx");
        text_to_docx("first line\nsecond & line", &out).unwrap();
        let text = docx_text(&out).unwrap();
        assert!(text.contains("first line"));
        assert!(text.contains("second & line"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn jpeg_dimensions_are_read_from_the_sof_marker() {
        let mut jpeg = vec![0xFF, 0xD8];
        // APP0 segment with a length of 4 (2 length bytes + 2 payload).
        jpeg.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00]);
        // SOF0: length 11, precision 8, height 20, width 30, 3 components.
        jpeg.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x14, 0x00, 0x1E, 0x03]);
        jpeg.push(0x00);
        assert_eq!(jpeg_info(&jpeg), Some((30, 20, 3)));
    }
}
