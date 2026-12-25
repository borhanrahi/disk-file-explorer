//! Pure pieces of quick search: name scoring, result kinds and the small
//! arithmetic evaluator that answers `12*3+1` right in the search box.

use serde::{Deserialize, Serialize};

/// Where a quick-search result comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchKind {
    Calculator,
    App,
    File,
    Folder,
    Bookmark,
    Setting,
}

impl SearchKind {
    pub fn label(self) -> &'static str {
        match self {
            SearchKind::Calculator => "Result",
            SearchKind::App => "App",
            SearchKind::File => "File",
            SearchKind::Folder => "Folder",
            SearchKind::Bookmark => "Bookmark",
            SearchKind::Setting => "Setting",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            SearchKind::Calculator => "calculator",
            SearchKind::App => "app",
            SearchKind::File => "file",
            SearchKind::Folder => "folder",
            SearchKind::Bookmark => "bookmark",
            SearchKind::Setting => "setting",
        }
    }
}

/// Case-insensitive byte search. Returns a byte offset that is always a char
/// boundary of `haystack`.
pub fn find_ignore_case(haystack: &str, needle: &str) -> Option<usize> {
    let haystack_bytes = haystack.as_bytes();
    let needle_bytes = needle.as_bytes();
    if needle_bytes.is_empty() {
        return Some(0);
    }
    if needle_bytes.len() > haystack_bytes.len() {
        return None;
    }
    for start in 0..=haystack_bytes.len() - needle_bytes.len() {
        if haystack_bytes[start..start + needle_bytes.len()].eq_ignore_ascii_case(needle_bytes)
            && haystack.is_char_boundary(start)
        {
            return Some(start);
        }
    }
    None
}

pub fn starts_ignore_case(haystack: &str, needle: &str) -> bool {
    haystack.len() >= needle.len()
        && haystack.as_bytes()[..needle.len()].eq_ignore_ascii_case(needle.as_bytes())
}

/// How well a file name answers a query. Higher is better; `None` means no
/// match. Allocation-free so it stays cheap over millions of names.
pub fn name_score(name: &str, query: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    if name.len() == query.len() && name.eq_ignore_ascii_case(query) {
        return Some(100);
    }
    if starts_ignore_case(name, query) {
        return Some(90);
    }
    let position = find_ignore_case(name, query)?;
    let before = name[..position].chars().next_back();
    let word_start = before.is_none_or(|character| !character.is_alphanumeric());
    Some(if word_start {
        75
    } else {
        60 - (position.min(40) as i32)
    })
}

/// A name score plus the boosts from learned picks and recency. `recency` is
/// the item's position in the most-recent list (0 is newest).
pub fn ranked_score(name: &str, query: &str, picks: u64, recency: Option<usize>) -> Option<i32> {
    let mut score = name_score(name, query)?;
    score += (picks.min(20) as i32) * 4;
    if let Some(position) = recency {
        score += 30 - (position.min(30) as i32);
    }
    if name.eq_ignore_ascii_case(query) {
        score += 1000;
    }
    Some(score)
}

/// Evaluate a small arithmetic expression with `+ - * / % ^` and
/// parentheses. `None` when the text is not arithmetic (a plain name, a bare
/// number or a malformed expression), so the search box never turns a file
/// name into a surprise number.
pub fn eval_expression(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let has_digit = trimmed.chars().any(|character| character.is_ascii_digit());
    let has_operator = trimmed
        .chars()
        .any(|character| matches!(character, '+' | '-' | '*' | '/' | '%' | '^' | '('));
    if !has_digit || !has_operator {
        return None;
    }
    let mut parser = Parser {
        characters: trimmed.chars().collect(),
        index: 0,
    };
    let value = parser.expression()?;
    parser.skip_spaces();
    if parser.index != parser.characters.len() || !value.is_finite() {
        return None;
    }
    Some(format_number(value))
}

struct Parser {
    characters: Vec<char>,
    index: usize,
}

impl Parser {
    fn skip_spaces(&mut self) {
        while self
            .characters
            .get(self.index)
            .is_some_and(|character| character.is_whitespace())
        {
            self.index += 1;
        }
    }

    fn peek(&mut self) -> Option<char> {
        self.skip_spaces();
        self.characters.get(self.index).copied()
    }

    fn eat(&mut self, character: char) -> bool {
        if self.peek() == Some(character) {
            self.index += 1;
            true
        } else {
            false
        }
    }

    fn expression(&mut self) -> Option<f64> {
        let mut value = self.term()?;
        loop {
            match self.peek() {
                Some('+') => {
                    self.index += 1;
                    value += self.term()?;
                }
                Some('-') => {
                    self.index += 1;
                    value -= self.term()?;
                }
                _ => return Some(value),
            }
        }
    }

    fn term(&mut self) -> Option<f64> {
        let mut value = self.power()?;
        loop {
            match self.peek() {
                Some('*') => {
                    self.index += 1;
                    value *= self.power()?;
                }
                Some('/') => {
                    self.index += 1;
                    let divisor = self.power()?;
                    if divisor == 0.0 {
                        return None;
                    }
                    value /= divisor;
                }
                Some('%') => {
                    self.index += 1;
                    let divisor = self.power()?;
                    if divisor == 0.0 {
                        return None;
                    }
                    value %= divisor;
                }
                _ => return Some(value),
            }
        }
    }

    fn power(&mut self) -> Option<f64> {
        let base = self.unary()?;
        if self.eat('^') {
            let exponent = self.power()?;
            Some(base.powf(exponent))
        } else {
            Some(base)
        }
    }

    fn unary(&mut self) -> Option<f64> {
        if self.eat('-') {
            Some(-self.unary()?)
        } else if self.eat('+') {
            self.unary()
        } else {
            self.primary()
        }
    }

    fn primary(&mut self) -> Option<f64> {
        if self.eat('(') {
            let value = self.expression()?;
            if !self.eat(')') {
                return None;
            }
            Some(value)
        } else {
            self.number()
        }
    }

    fn number(&mut self) -> Option<f64> {
        self.skip_spaces();
        let start = self.index;
        while self
            .characters
            .get(self.index)
            .is_some_and(|character| character.is_ascii_digit() || *character == '.')
        {
            self.index += 1;
        }
        if start == self.index {
            return None;
        }
        self.characters[start..self.index]
            .iter()
            .collect::<String>()
            .parse()
            .ok()
    }
}

fn format_number(value: f64) -> String {
    if (value - value.round()).abs() < 1e-9 && value.abs() < 1e15 {
        format!("{}", value.round() as i64)
    } else {
        let text = format!("{value:.10}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoring_prefers_exact_then_prefix_then_word_start() {
        assert_eq!(name_rank("report.pdf", "report.pdf"), 100);
        assert!(
            name_score("report.pdf", "rep").unwrap() > name_score("my-report.pdf", "rep").unwrap()
        );
        assert!(
            name_score("my-report.pdf", "report").unwrap()
                > name_score("myreport.pdf", "report").unwrap()
        );
        assert_eq!(name_score("report.pdf", "zzz"), None);
    }

    fn name_rank(name: &str, query: &str) -> i32 {
        name_score(name, query).unwrap()
    }

    #[test]
    fn case_insensitive_search_handles_unicode() {
        assert_eq!(find_ignore_case("Héllo.TXT", "hello"), None);
        assert_eq!(find_ignore_case("Héllo.TXT", "éllo"), Some(1));
        assert!(starts_ignore_case("Photo.PNG", "photo"));
        assert_eq!(find_ignore_case("abc", "bc"), Some(1));
    }

    #[test]
    fn picks_and_recency_raise_the_score() {
        let plain = ranked_score("notes.txt", "notes", 0, None).unwrap();
        let picked = ranked_score("notes.txt", "notes", 5, None).unwrap();
        let recent = ranked_score("notes.txt", "notes", 0, Some(0)).unwrap();
        assert!(picked > plain);
        assert!(recent > plain);
    }

    #[test]
    fn calculator_handles_arithmetic() {
        assert_eq!(eval_expression("2+3*4"), Some("14".to_string()));
        assert_eq!(eval_expression("(2+3)*4"), Some("20".to_string()));
        assert_eq!(eval_expression("10/4"), Some("2.5".to_string()));
        assert_eq!(eval_expression("2^10"), Some("1024".to_string()));
        assert_eq!(eval_expression(" 7 % 4 "), Some("3".to_string()));
        assert_eq!(eval_expression("-3 + 1"), Some("-2".to_string()));
    }

    #[test]
    fn calculator_stays_out_of_the_way() {
        assert_eq!(eval_expression("report"), None);
        assert_eq!(eval_expression("2024"), None);
        assert_eq!(eval_expression("1/0"), None);
        assert_eq!(eval_expression("2+"), None);
        assert_eq!(eval_expression("(1+2"), None);
    }
}
