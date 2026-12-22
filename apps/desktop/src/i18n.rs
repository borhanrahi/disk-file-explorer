//! A small message catalog.
//!
//! English source text is the key; a table maps it to the chosen language.
//! Missing entries stay English, so a half-translated app still reads.

use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Language {
    English,
    Bengali,
}

static CURRENT: Mutex<Language> = Mutex::new(Language::English);

/// The languages the settings page offers, as (id, label).
pub const LANGUAGES: [(&str, &str); 2] = [("English", "English"), ("Bengali", "বাংলা")];

/// Switch the catalog's language from a stored setting.
pub fn apply(name: &str) {
    let language = if name.eq_ignore_ascii_case("bengali")
        || name.eq_ignore_ascii_case("bangla")
        || name == "বাংলা"
    {
        Language::Bengali
    } else {
        Language::English
    };
    if let Ok(mut current) = CURRENT.lock() {
        *current = language;
    }
}

pub fn current() -> Language {
    CURRENT
        .lock()
        .map(|language| *language)
        .unwrap_or(Language::English)
}

/// The stored id of the current language ("English" / "Bengali").
pub fn id() -> &'static str {
    match current() {
        Language::English => "English",
        Language::Bengali => "Bengali",
    }
}

/// Translate English source text; unknown text stays English.
pub fn t(english: &'static str) -> &'static str {
    match current() {
        Language::English => english,
        Language::Bengali => BENGALI
            .iter()
            .find(|(key, _)| *key == english)
            .map(|(_, value)| *value)
            .unwrap_or(english),
    }
}

const BENGALI: &[(&str, &str)] = &[
    ("Dashboard", "ড্যাশবোর্ড"),
    ("Explorer", "এক্সপ্লোরার"),
    ("Disk Analyzer", "ডিস্ক অ্যানালাইজার"),
    ("Media Engine", "মিডিয়া ইঞ্জিন"),
    ("Storage", "স্টোরেজ"),
    ("Junk Cleaner", "জাঙ্ক ক্লিনার"),
    ("Uninstaller", "আনইনস্টলার"),
    ("Settings", "সেটিংস"),
    ("QUICK ACCESS", "কুইক অ্যাক্সেস"),
    ("DRIVES", "ড্রাইভ"),
    ("REMOTE", "রিমোট"),
    ("NETWORK", "নেটওয়ার্ক"),
    ("New folder", "নতুন ফোল্ডার"),
    ("Sessions", "সেশন"),
    ("Command", "কমান্ড"),
    ("Language", "ভাষা"),
    ("Appearance", "চেহারা"),
    ("English", "ইংরেজি"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translations_fall_back_to_english() {
        apply("English");
        assert_eq!(t("Dashboard"), "Dashboard");
        apply("Bengali");
        assert_eq!(t("Dashboard"), "ড্যাশবোর্ড");
        // Text without a translation stays readable.
        assert_eq!(t("Something else"), "Something else");
        assert_eq!(id(), "Bengali");
        apply("English");
    }
}
