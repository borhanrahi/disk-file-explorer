//! Parsers behind the extended preview viewers: CSV/TSV tables, `.eml` mail,
//! hex dumps, Word documents, text detection and right-to-left detection.

use std::path::Path;

// --- CSV / TSV --------------------------------------------------------------

/// A parsed table: the first row is the header.
#[derive(Debug, Clone, Default)]
pub struct CsvTable {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub columns: usize,
    /// Rows in the file beyond the ones kept.
    pub more: usize,
}

/// The separator that splits the first lines most consistently.
pub fn detect_csv_separator(sample: &str) -> char {
    let lines: Vec<&str> = sample
        .lines()
        .take(20)
        .filter(|line| !line.trim().is_empty())
        .collect();
    let mut best = (',', 0usize);
    for separator in ['\t', ';', ',', '|'] {
        let counts: Vec<usize> = lines
            .iter()
            .map(|line| line.matches(separator).count())
            .collect();
        let first = counts.first().copied().unwrap_or(0);
        if first > 0 && counts.iter().all(|count| *count == first) && first > best.1 {
            best = (separator, first);
        }
    }
    if best.1 > 0 {
        return best.0;
    }
    ['\t', ';', ',']
        .into_iter()
        .max_by_key(|separator| sample.matches(*separator).count())
        .unwrap_or(',')
}

/// RFC 4180-style parsing: quotes, doubled quotes, separators and line breaks
/// inside quotes. Returns the rows kept and how many more were left out.
pub fn parse_csv(text: &str, separator: char, max_rows: usize) -> (Vec<Vec<String>>, usize) {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    let mut extra = 0usize;
    while let Some(ch) = chars.next() {
        if quoted {
            match ch {
                '"' if chars.peek() == Some(&'"') => {
                    field.push('"');
                    chars.next();
                }
                '"' => quoted = false,
                _ => field.push(ch),
            }
            continue;
        }
        match ch {
            '"' if field.is_empty() => quoted = true,
            ch if ch == separator => row.push(std::mem::take(&mut field)),
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut field));
                if rows.len() < max_rows {
                    rows.push(std::mem::take(&mut row));
                } else {
                    row.clear();
                    extra += 1;
                }
            }
            _ => field.push(ch),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        if rows.len() < max_rows {
            rows.push(row);
        } else {
            extra += 1;
        }
    }
    (rows, extra)
}

const CSV_READ_MAX: u64 = 16 << 20;
const CSV_ROWS_MAX: usize = 2000;

/// Read a CSV/TSV file into a table (up to 16 MB and 2000 rows).
pub fn load_csv(path: &Path) -> Result<CsvTable, String> {
    use std::io::Read;
    let mut buffer = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(CSV_READ_MAX).read_to_end(&mut buffer))
        .map_err(|error| error.to_string())?;
    let text = String::from_utf8_lossy(&buffer);
    let text = text.trim_start_matches('\u{feff}');
    let separator = if path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("tsv"))
    {
        '\t'
    } else {
        let mut cut = text.len().min(64 << 10);
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        detect_csv_separator(&text[..cut])
    };
    let (mut rows, more) = parse_csv(text, separator, CSV_ROWS_MAX);
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    for row in rows.iter_mut() {
        if row.len() < columns {
            row.resize(columns, String::new());
        }
    }
    let headers = if rows.is_empty() {
        Vec::new()
    } else {
        rows.remove(0)
    };
    Ok(CsvTable {
        headers,
        rows,
        columns,
        more,
    })
}

// --- Email (.eml) -----------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EmailPreview {
    pub subject: String,
    pub from: String,
    pub to: String,
    pub date: String,
    pub body: String,
    /// (name, decoded size in bytes)
    pub attachments: Vec<(String, usize)>,
}

/// Parse a raw RFC 822 message: headers, multipart bodies, base64 and
/// quoted-printable transfer encodings, plain text preferred over HTML.
pub fn parse_eml(bytes: &[u8]) -> Result<EmailPreview, String> {
    let mut mail = EmailPreview::default();
    let mut collected = false;
    parse_entity(bytes, &mut mail, &mut collected, true);
    if mail.subject.is_empty()
        && mail.from.is_empty()
        && mail.body.is_empty()
        && mail.attachments.is_empty()
        && !collected
    {
        return Err("This file is not a readable e-mail message".to_string());
    }
    Ok(mail)
}

fn decode_latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| *byte as char).collect()
}

fn decode_charset(bytes: &[u8], charset: &str) -> String {
    let charset = charset.trim().trim_matches('"').to_ascii_lowercase();
    match charset.as_str() {
        "utf-8" | "utf8" | "us-ascii" | "ascii" => String::from_utf8_lossy(bytes).into_owned(),
        "iso-8859-1" | "latin1" | "latin-1" | "windows-1252" | "cp1252" => decode_latin1(bytes),
        "utf-16le" if bytes.len() >= 2 => {
            let units: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        "utf-16be" if bytes.len() >= 2 => {
            let units: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => {
            if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
                String::from_utf8_lossy(&bytes[3..]).into_owned()
            } else {
                String::from_utf8_lossy(bytes).into_owned()
            }
        }
    }
}

fn split_header_body(bytes: &[u8]) -> (&[u8], &[u8]) {
    if let Some(position) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
        return (&bytes[..position], &bytes[position + 4..]);
    }
    if let Some(position) = bytes.windows(2).position(|window| window == b"\n\n") {
        return (&bytes[..position], &bytes[position + 2..]);
    }
    (bytes, &[])
}

/// Headers as lowercase names with unfolded, trimmed values.
fn parse_headers(bytes: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(bytes);
    let mut lines: Vec<String> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if line.starts_with([' ', '\t']) {
            if let Some(last) = lines.last_mut() {
                last.push(' ');
                last.push_str(line.trim());
            }
        } else {
            lines.push(line.to_string());
        }
    }
    lines
        .into_iter()
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((name.trim().to_ascii_lowercase(), value.trim().to_string()))
        })
        .collect()
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

fn header_param(value: &str, name: &str) -> Option<String> {
    for part in value.split(';').skip(1) {
        if let Some((key, raw)) = part.split_once('=') {
            if key.trim().eq_ignore_ascii_case(name) {
                return Some(raw.trim().trim_matches('"').to_string());
            }
        }
    }
    None
}

fn decode_base64(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in input {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => continue,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    out
}

fn decode_quoted_printable(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        let byte = input[index];
        if byte == b'=' {
            if index + 1 < input.len() && input[index + 1] == b'\n' {
                index += 2;
                continue;
            }
            if index + 2 < input.len() && input[index + 1] == b'\r' && input[index + 2] == b'\n' {
                index += 3;
                continue;
            }
            if index + 2 < input.len() {
                let hex = &input[index + 1..index + 3];
                if let Ok(text) = std::str::from_utf8(hex) {
                    if let Ok(value) = u8::from_str_radix(text, 16) {
                        out.push(value);
                        index += 3;
                        continue;
                    }
                }
            }
        }
        out.push(byte);
        index += 1;
    }
    out
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        rest = &rest[index..];
        let Some(end) = rest.find(';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        if end > 12 {
            out.push('&');
            rest = &rest[1..];
            continue;
        }
        let entity = &rest[1..end];
        let replacement = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some(' '),
            _ => entity
                .strip_prefix('#')
                .and_then(|number| {
                    if let Some(hex) = number.strip_prefix(['x', 'X']) {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        number.parse::<u32>().ok()
                    }
                })
                .and_then(char::from_u32),
        };
        if let Some(ch) = replacement {
            out.push(ch);
        } else {
            out.push_str(&rest[..=end]);
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Strip tags from an HTML mail body, keeping paragraph structure.
pub fn html_to_text(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut text = String::new();
    let bytes = html.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'<' {
            let Some(end) = html[index..].find('>') else {
                break;
            };
            let tag = lower[index + 1..index + end].trim_start();
            let closing = tag.starts_with('/');
            let name: String = tag
                .trim_start_matches('/')
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric())
                .collect();
            if !closing && (name == "script" || name == "style") {
                let close = format!("</{name}");
                if let Some(relative) = lower[index + end + 1..].find(&close) {
                    let after = index + end + 1 + relative;
                    if let Some(close_end) = html[after..].find('>') {
                        index = after + close_end + 1;
                        continue;
                    }
                }
            }
            if matches!(
                name.as_str(),
                "br" | "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
            ) {
                if !text.ends_with('\n') {
                    text.push('\n');
                }
                if closing && name != "br" && !text.ends_with("\n\n") {
                    text.push('\n');
                }
            }
            index += end + 1;
            continue;
        }
        let next = html[index..]
            .find('<')
            .map(|offset| index + offset)
            .unwrap_or(bytes.len());
        text.push_str(&decode_entities(&html[index..next]));
        index = next;
    }
    let lines: Vec<String> = text
        .lines()
        .map(|line| line.trim_end().to_string())
        .collect();
    let mut cleaned = lines.join("\n");
    while cleaned.contains("\n\n\n") {
        cleaned = cleaned.replace("\n\n\n", "\n\n");
    }
    cleaned.trim().to_string()
}

fn parse_entity(bytes: &[u8], mail: &mut EmailPreview, collected: &mut bool, top: bool) {
    let (head, body) = split_header_body(bytes);
    let headers = parse_headers(head);
    if top {
        if let Some(value) = header(&headers, "subject") {
            mail.subject = decode_entities(value);
        }
        if let Some(value) = header(&headers, "from") {
            mail.from = value.to_string();
        }
        if let Some(value) = header(&headers, "to") {
            mail.to = value.to_string();
        }
        if let Some(value) = header(&headers, "date") {
            mail.date = value.to_string();
        }
    }
    let content_type = header(&headers, "content-type").unwrap_or("text/plain");
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or("text/plain")
        .trim()
        .to_ascii_lowercase();
    let charset = header_param(content_type, "charset").unwrap_or_else(|| "utf-8".to_string());
    let encoding = header(&headers, "content-transfer-encoding")
        .unwrap_or("7bit")
        .to_ascii_lowercase();
    let disposition = header(&headers, "content-disposition").unwrap_or("");
    let filename = header_param(disposition, "filename")
        .or_else(|| header_param(content_type, "name"));

    if mime.starts_with("multipart/") {
        let boundary = header_param(content_type, "boundary").unwrap_or_default();
        if !boundary.is_empty() {
            let marker = format!("--{boundary}");
            let text = String::from_utf8_lossy(body);
            let mut parts = Vec::new();
            let mut current: Option<String> = None;
            for line in text.lines() {
                let trimmed = line.trim_end_matches('\r');
                if trimmed == marker || trimmed == format!("{marker}--") {
                    if let Some(part) = current.take() {
                        parts.push(part);
                    }
                    if trimmed.ends_with("--") {
                        break;
                    }
                    current = Some(String::new());
                    continue;
                }
                if let Some(part) = current.as_mut() {
                    part.push_str(trimmed);
                    part.push_str("\r\n");
                }
            }
            if let Some(part) = current {
                parts.push(part);
            }
            for part in parts {
                parse_entity(part.as_bytes(), mail, collected, false);
                if !mail.body.is_empty() && mail.attachments.iter().any(|_| true) {
                    // keep reading for more attachments
                }
            }
            return;
        }
    }

    let decoded = match encoding.trim() {
        "base64" => decode_base64(body),
        "quoted-printable" => decode_quoted_printable(body),
        _ => body.to_vec(),
    };

    if mime == "message/rfc822" {
        parse_entity(&decoded, mail, collected, false);
        return;
    }
    if let Some(name) = filename {
        if mime.starts_with("text/") && mime == "text/plain" && !decoded.is_empty() {
            // inline text attachment: still listed
        }
        mail.attachments.push((decode_entities(&name), decoded.len()));
        return;
    }
    if mime == "text/plain" {
        let text = decode_charset(&decoded, &charset).trim().to_string();
        if !text.is_empty() && !*collected {
            mail.body = text;
            *collected = true;
        }
    } else if mime == "text/html" {
        let text = html_to_text(&decode_charset(&decoded, &charset));
        if !text.is_empty() && !*collected {
            mail.body = text;
            *collected = true;
        }
    } else if !top && !mime.starts_with("multipart/") {
        mail.attachments.push((
            filename.unwrap_or_else(|| mime.clone()),
            decoded.len(),
        ));
    }
}

// --- Hex dump ---------------------------------------------------------------

pub const HEX_ROW: usize = 16;

/// One hex row: offset, the 16 bytes in two groups of eight, their ASCII.
pub fn hex_row(bytes: &[u8], row: usize) -> (String, String, String) {
    let start = row * HEX_ROW;
    let end = (start + HEX_ROW).min(bytes.len());
    let chunk = if start < bytes.len() {
        &bytes[start..end]
    } else {
        &[]
    };
    let mut hex = String::with_capacity(HEX_ROW * 3 + 1);
    for index in 0..HEX_ROW {
        if index == 8 {
            hex.push(' ');
        }
        match chunk.get(index) {
            Some(byte) => {
                use std::fmt::Write;
                let _ = write!(hex, "{byte:02X} ");
            }
            None => hex.push_str("   "),
        }
    }
    let ascii: String = chunk
        .iter()
        .map(|byte| {
            if (0x20..0x7f).contains(byte) {
                *byte as char
            } else {
                '·'
            }
        })
        .collect();
    (format!("{start:08X}"), hex.trim_end().to_string(), ascii)
}

/// Read the first `max` bytes of a file and its full length.
pub fn hex_head(path: &Path, max: usize) -> Result<(Vec<u8>, u64), String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let total = file.metadata().map_err(|error| error.to_string())?.len();
    let mut buffer = Vec::with_capacity(max.min(total as usize));
    file.take(max as u64)
        .read_to_end(&mut buffer)
        .map_err(|error| error.to_string())?;
    Ok((buffer, total))
}

// --- Documents --------------------------------------------------------------

/// Text of a `.docx` document: the XML inside the zip, with paragraphs kept.
pub fn docx_text(bytes: &[u8]) -> Result<String, String> {
    let cursor = std::io::Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(cursor).map_err(|error| error.to_string())?;
    let mut xml = String::new();
    {
        use std::io::Read;
        let mut file = archive
            .by_name("word/document.xml")
            .map_err(|_| "This Word file has no document text".to_string())?;
        file.read_to_string(&mut xml)
            .map_err(|error| error.to_string())?;
    }
    let mut text = String::with_capacity(xml.len() / 4);
    let mut rest = xml.as_str();
    while let Some(start) = rest.find('<') {
        text.push_str(&decode_entities(&rest[..start]));
        let Some(end) = rest[start..].find('>') else {
            break;
        };
        let tag = rest[start + 1..start + end].trim();
        if tag.starts_with("/w:p") || tag.starts_with("/w:tr") {
            text.push('\n');
        } else if tag.starts_with("w:tab") {
            text.push('\t');
        } else if tag.starts_with("w:br") || tag.starts_with("w:cr") {
            text.push('\n');
        }
        rest = &rest[start + end + 1..];
    }
    Ok(text
        .lines()
        .map(|line| line.trim_end())
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string())
}

/// True when the first bytes look like text rather than a binary file.
pub fn looks_like_text(head: &[u8]) -> bool {
    if head.is_empty() {
        return true;
    }
    if head.starts_with(&[0xEF, 0xBB, 0xBF]) || head.starts_with(&[0xFF, 0xFE]) {
        return true;
    }
    let sample = &head[..head.len().min(8192)];
    !sample.iter().any(|byte| *byte == 0)
}

// --- Right-to-left text -----------------------------------------------------

/// Hebrew, Arabic, Syriac, Thaana and NKo ranges.
pub fn is_rtl_char(ch: char) -> bool {
    matches!(ch as u32,
        0x0590..=0x05FF
        | 0x0600..=0x06FF
        | 0x0700..=0x074F
        | 0x0750..=0x077F
        | 0x0780..=0x07BF
        | 0x07C0..=0x07FF
        | 0x08A0..=0x08FF
        | 0xFB1D..=0xFDFF
        | 0xFE70..=0xFEFF)
}

/// True when the first strong character of the text is right-to-left.
pub fn first_strong_is_rtl(text: &str) -> bool {
    for ch in text.chars() {
        if is_rtl_char(ch) {
            return true;
        }
        if ch.is_alphabetic() {
            return false;
        }
    }
    false
}

/// True when the text has any right-to-left letters.
pub fn has_rtl(text: &str) -> bool {
    text.chars().take(200_000).any(is_rtl_char)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_detects_separator_and_quotes() {
        let sample = "name;note;size\n\"a; b\";\"say \"\"hi\"\"\";12\nc;d;3\n";
        assert_eq!(detect_csv_separator(sample), ';');
        let (rows, more) = parse_csv(sample, ';', 100);
        assert_eq!(more, 0);
        assert_eq!(rows[1], vec!["a; b", "say \"hi\"", "12"]);
        assert_eq!(rows.len(), 3);
        let (rows, more) = parse_csv(sample, ';', 2);
        assert_eq!(rows.len(), 2);
        assert_eq!(more, 1);
    }

    #[test]
    fn csv_file_has_header_and_padded_rows() {
        let dir = std::env::temp_dir().join(format!("dfe-csv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("data.csv");
        std::fs::write(&path, "name,age\nAda,36\nLinus\n").unwrap();
        let table = load_csv(&path).unwrap();
        assert_eq!(table.headers, vec!["name", "age"]);
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[1], vec!["Linus", ""]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn eml_parses_headers_plain_body_and_attachment() {
        let message = concat!(
            "From: Ada Lovelace <ada@example.com>\r\n",
            "To: Bob <bob@example.com>\r\n",
            "Subject: Hello &amp; welcome\r\n",
            "Date: Fri, 19 Dec 2026 10:00:00 +0000\r\n",
            "MIME-Version: 1.0\r\n",
            "Content-Type: multipart/mixed; boundary=\"mix\"\r\n",
            "\r\n",
            "--mix\r\n",
            "Content-Type: text/plain; charset=utf-8\r\n",
            "Content-Transfer-Encoding: quoted-printable\r\n",
            "\r\n",
            "Line one=2E\r\nLine two\r\n",
            "--mix\r\n",
            "Content-Type: application/pdf; name=\"report.pdf\"\r\n",
            "Content-Disposition: attachment; filename=\"report.pdf\"\r\n",
            "Content-Transfer-Encoding: base64\r\n",
            "\r\n",
            "aGVsbG8=\r\n",
            "--mix--\r\n",
        );
        let mail = parse_eml(message.as_bytes()).unwrap();
        assert_eq!(mail.subject, "Hello & welcome");
        assert_eq!(mail.from, "Ada Lovelace <ada@example.com>");
        assert_eq!(mail.to, "Bob <bob@example.com>");
        assert_eq!(mail.body, "Line one.\r\nLine two");
        assert_eq!(mail.attachments, vec![("report.pdf".to_string(), 5)]);
    }

    #[test]
    fn eml_html_only_falls_back_to_text() {
        let message = "Subject: Html\r\nContent-Type: text/html\r\n\r\n<p>Hello <b>there</b></p><script>x()</script>";
        let mail = parse_eml(message.as_bytes()).unwrap();
        assert_eq!(mail.body, "Hello there");
    }

    #[test]
    fn hex_rows_show_offset_bytes_and_ascii() {
        let bytes = b"Hello, world! 1234567890";
        let (offset, hex, ascii) = hex_row(bytes, 0);
        assert_eq!(offset, "00000000");
        assert_eq!(hex, "48 65 6C 6C 6F 2C 20 77  6F 72 6C 64 21 20 31 32");
        assert_eq!(ascii, "Hello, world! 12");
        let (offset, _, ascii) = hex_row(&[0x41, 0x00, 0xFF], 0);
        assert_eq!(offset, "00000000");
        assert_eq!(ascii, "A··");
    }

    #[test]
    fn docx_text_reads_paragraphs() {
        let mut buffer = Vec::new();
        {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut buffer));
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file("word/document.xml", options).unwrap();
            use std::io::Write;
            zip.write_all(
                b"<w:document><w:body><w:p><w:r><w:t>Hello</w:t></w:r><w:r><w:t xml:space=\"preserve\"> world</w:t></w:r></w:p><w:p><w:r><w:t>Second &amp; last</w:t></w:r></w:p></w:body></w:document>",
            )
            .unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(docx_text(&buffer).unwrap(), "Hello world\nSecond & last");
    }

    #[test]
    fn rtl_detection_handles_hebrew_and_arabic() {
        assert!(first_strong_is_rtl("שלום עולם"));
        assert!(first_strong_is_rtl("مرحبا"));
        assert!(!first_strong_is_rtl("Hello مرحبا"));
        assert!(has_rtl("Hello مرحبا"));
        assert!(!has_rtl("plain text"));
    }
}
