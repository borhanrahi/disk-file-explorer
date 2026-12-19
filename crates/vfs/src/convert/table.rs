//! Table conversions: CSV, TSV, JSON, HTML tables and Markdown tables.
//! The first row is the header everywhere.

use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    pub rows: Vec<Vec<String>>,
}

impl Table {
    pub fn header(&self) -> &[String] {
        self.rows.first().map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

pub fn convert(source: &Path, target: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(source)
        .map_err(|error| format!("Could not read the table: {error}"))?;
    let table = read_text(&text, &extension(source))?;
    let extension = extension(target);
    let output = match extension.as_str() {
        "csv" => to_delimited(&table, ','),
        "tsv" => to_delimited(&table, '\t'),
        "json" => to_json(&table),
        "html" => to_html(&table),
        "md" => to_markdown(&table),
        other => return Err(format!("Unsupported table format: {other}")),
    };
    std::fs::write(target, output).map_err(|error| format!("Could not write the table: {error}"))
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|extension| extension.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

pub fn read_text(text: &str, extension: &str) -> Result<Table, String> {
    Ok(match extension {
        "csv" => parse_delimited(text, ','),
        "tsv" => parse_delimited(text, '\t'),
        "json" => parse_json(text)?,
        "html" | "htm" => parse_html(text),
        "md" | "markdown" => parse_markdown(text),
        other => return Err(format!("Unsupported table format: {other}")),
    })
}

// ---- CSV / TSV ----

pub fn parse_delimited(text: &str, separator: char) -> Table {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if quoted {
            if character == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            } else {
                field.push(character);
            }
            continue;
        }
        match character {
            '"' if field.is_empty() => quoted = true,
            character if character == separator => row.push(std::mem::take(&mut field)),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            '\n' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            other => field.push(other),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows.retain(|row| !(row.len() == 1 && row[0].trim().is_empty()));
    Table { rows }
}

pub fn to_delimited(table: &Table, separator: char) -> String {
    let mut output = String::new();
    for row in &table.rows {
        for (index, field) in row.iter().enumerate() {
            if index > 0 {
                output.push(separator);
            }
            let needs_quotes = field.contains(separator)
                || field.contains('"')
                || field.contains('\n')
                || field.contains('\r');
            if needs_quotes {
                output.push('"');
                output.push_str(&field.replace('"', "\"\""));
                output.push('"');
            } else {
                output.push_str(field);
            }
        }
        output.push('\n');
    }
    output
}

// ---- JSON ----

fn parse_json(text: &str) -> Result<Table, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("Invalid JSON: {error}"))?;
    let mut rows = Vec::new();
    match value {
        serde_json::Value::Array(items) => {
            let mut header: Vec<String> = Vec::new();
            let mut object_rows = Vec::new();
            let mut array_rows = Vec::new();
            for item in items {
                match item {
                    serde_json::Value::Object(map) => {
                        for key in map.keys() {
                            if !header.contains(key) {
                                header.push(key.clone());
                            }
                        }
                        object_rows.push(map);
                    }
                    serde_json::Value::Array(values) => {
                        array_rows.push(values.into_iter().map(json_cell).collect::<Vec<_>>())
                    }
                    other => array_rows.push(vec![json_cell(other)]),
                }
            }
            if !object_rows.is_empty() {
                rows.push(header.clone());
                for object in object_rows {
                    rows.push(
                        header
                            .iter()
                            .map(|key| object.get(key).cloned().map(json_cell).unwrap_or_default())
                            .collect(),
                    );
                }
            } else {
                rows.extend(array_rows);
            }
        }
        serde_json::Value::Object(map) => {
            rows.push(vec!["key".to_string(), "value".to_string()]);
            for (key, value) in map {
                rows.push(vec![key, json_cell(value)]);
            }
        }
        other => {
            rows.push(vec!["value".to_string()]);
            rows.push(vec![json_cell(other)]);
        }
    }
    Ok(Table { rows })
}

fn json_cell(value: serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(text) => text,
        serde_json::Value::Bool(flag) => flag.to_string(),
        serde_json::Value::Number(number) => number.to_string(),
        other => other.to_string(),
    }
}

fn to_json(table: &Table) -> String {
    let header = table.header();
    let mut items = Vec::new();
    for row in table.rows.iter().skip(1) {
        let mut object = serde_json::Map::new();
        for (index, cell) in row.iter().enumerate() {
            let key = header
                .get(index)
                .cloned()
                .unwrap_or_else(|| format!("column{}", index + 1));
            object.insert(key, serde_json::Value::String(cell.clone()));
        }
        items.push(serde_json::Value::Object(object));
    }
    if items.is_empty() && !header.is_empty() {
        // A header-only table still shows its columns.
        let mut object = serde_json::Map::new();
        for key in header {
            object.insert(key.clone(), serde_json::Value::String(String::new()));
        }
        items.push(serde_json::Value::Object(object));
    }
    serde_json::to_string_pretty(&serde_json::Value::Array(items)).unwrap_or_default()
}

// ---- HTML ----

fn parse_html(text: &str) -> Table {
    let lower = text.to_lowercase();
    let mut rows = Vec::new();
    let mut cursor = 0usize;
    while let Some(start) = lower[cursor..].find("<tr") {
        let start = cursor + start;
        let Some(end) = lower[start..].find("</tr>") else {
            break;
        };
        let end = start + end;
        let block = &text[start..end];
        let block_lower = &lower[start..end];
        let mut row = Vec::new();
        let mut cell_cursor = 0usize;
        loop {
            let Some(cell_start) = find_cell_start(block_lower, cell_cursor) else {
                break;
            };
            let Some(content_start) = block[cell_start..].find('>') else {
                break;
            };
            let content_start = cell_start + content_start + 1;
            let Some(cell_end) = block_lower[content_start..].find("</t") else {
                break;
            };
            let cell_end = content_start + cell_end;
            row.push(clean_html(&block[content_start..cell_end]));
            cell_cursor = cell_end;
        }
        if !row.is_empty() {
            rows.push(row);
        }
        cursor = end + 5;
    }
    Table { rows }
}

fn find_cell_start(block: &str, from: usize) -> Option<usize> {
    let td = block[from..].find("<td").map(|index| from + index);
    let th = block[from..].find("<th").map(|index| from + index);
    match (td, th) {
        (Some(td), Some(th)) => Some(td.min(th)),
        (Some(td), None) => Some(td),
        (None, Some(th)) => Some(th),
        (None, None) => None,
    }
}

fn to_html(table: &Table) -> String {
    let mut output = String::from("<table>\n");
    for (index, row) in table.rows.iter().enumerate() {
        let tag = if index == 0 { "th" } else { "td" };
        output.push_str("  <tr>");
        for cell in row {
            output.push_str(&format!("<{tag}>{}</{tag}>", escape_html(cell)));
        }
        output.push_str("</tr>\n");
    }
    output.push_str("</table>\n");
    output
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn clean_html(text: &str) -> String {
    let mut output = String::new();
    let mut in_tag = false;
    for character in text.chars() {
        match character {
            '<' => in_tag = true,
            '>' => in_tag = false,
            other if !in_tag => output.push(other),
            _ => {}
        }
    }
    decode_entities(output.trim())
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

// ---- Markdown ----

fn parse_markdown(text: &str) -> Table {
    let mut rows = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if !line.contains('|') {
            continue;
        }
        let inner = line.trim_matches('|');
        if inner
            .chars()
            .all(|character| matches!(character, '-' | ':' | ' ' | '|'))
        {
            continue;
        }
        let cells: Vec<String> = inner
            .split('|')
            .map(|cell| cell.trim().replace("\\|", "|").to_string())
            .collect();
        rows.push(cells);
    }
    Table { rows }
}

fn to_markdown(table: &Table) -> String {
    if table.rows.is_empty() {
        return String::new();
    }
    let escape = |cell: &str| cell.replace('|', "\\|").replace('\n', " ");
    let mut output = String::new();
    let header = &table.rows[0];
    output.push('|');
    for cell in header {
        output.push_str(&format!(" {} |", escape(cell)));
    }
    output.push('\n');
    output.push('|');
    for _ in header {
        output.push_str(" --- |");
    }
    output.push('\n');
    for row in table.rows.iter().skip(1) {
        output.push('|');
        for cell in row {
            output.push_str(&format!(" {} |", escape(cell)));
        }
        output.push('\n');
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_quotes_round_trip() {
        let text = "name,note\nalice,\"hello, world\"\nbob,\"say \"\"hi\"\"\"\n";
        let table = parse_delimited(text, ',');
        assert_eq!(table.rows.len(), 3);
        assert_eq!(table.rows[1], vec!["alice", "hello, world"]);
        assert_eq!(table.rows[2], vec!["bob", "say \"hi\""]);
        let back = to_delimited(&table, ',');
        assert_eq!(parse_delimited(&back, ','), table);
    }

    #[test]
    fn json_objects_become_a_table_and_back() {
        let table = parse_json(r#"[{"a":1,"b":"x"},{"a":2,"b":"y"}]"#).unwrap();
        assert_eq!(table.rows[0], vec!["a", "b"]);
        assert_eq!(table.rows[2], vec!["2", "y"]);
        let json = to_json(&table);
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed[1]["b"], "y");
    }

    #[test]
    fn markdown_tables_parse_and_write() {
        let table = parse_markdown("| a | b |\n| --- | --- |\n| 1 | 2 |\n");
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[1], vec!["1", "2"]);
        let rendered = to_markdown(&table);
        assert_eq!(parse_markdown(&rendered), table);
    }

    #[test]
    fn html_tables_parse_and_write() {
        let table = parse_html(
            "<table><tr><th>a</th><th>b</th></tr><tr><td>1 &amp; 2</td><td>x</td></tr></table>",
        );
        assert_eq!(table.rows[0], vec!["a", "b"]);
        assert_eq!(table.rows[1], vec!["1 & 2", "x"]);
        let html = to_html(&table);
        assert!(html.contains("<th>a</th>"));
    }
}
