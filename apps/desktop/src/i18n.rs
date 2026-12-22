//! Fluent message catalog: one `.ftl` file per language, all Rust-native.
//!
//! Messages are addressed by id (`t("page-dashboard")`). A language that is
//! missing a message falls back to English, so a sparse locale still reads.

use std::sync::Mutex;

use fluent_bundle::{FluentBundle, FluentResource};
use unic_langid::LanguageIdentifier;

/// One language the picker can offer.
pub struct Language {
    /// Stored in `settings.json`, e.g. `bn`.
    pub id: &'static str,
    /// English name, for searching the picker.
    pub label: &'static str,
    /// The language's own name, shown in the picker.
    pub native: &'static str,
    /// Fluent messages; a sparse file is fine.
    source: &'static str,
}

macro_rules! languages {
    ($($id:literal => $label:literal, $native:literal, $file:literal;)*) => {
        /// Every language, English first.
        pub const LANGUAGES: &[Language] = &[$(
            Language {
                id: $id,
                label: $label,
                native: $native,
                source: include_str!(concat!("../locales/", $file)),
            },
        )*];
    };
}

languages! {
    "en" => "English", "English", "en.ftl";
    "bn" => "Bengali", "বাংলা", "bn.ftl";
    "hi" => "Hindi", "हिन्दी", "hi.ftl";
    "mr" => "Marathi", "मराठी", "mr.ftl";
    "gu" => "Gujarati", "ગુજરાતી", "gu.ftl";
    "pa" => "Punjabi", "ਪੰਜਾਬੀ", "pa.ftl";
    "ta" => "Tamil", "தமிழ்", "ta.ftl";
    "te" => "Telugu", "తెలుగు", "te.ftl";
    "ur" => "Urdu", "اردو", "ur.ftl";
    "ar" => "Arabic", "العربية", "ar.ftl";
    "fa" => "Persian", "فارسی", "fa.ftl";
    "tr" => "Turkish", "Türkçe", "tr.ftl";
    "he" => "Hebrew", "עברית", "he.ftl";
    "el" => "Greek", "Ελληνικά", "el.ftl";
    "ru" => "Russian", "Русский", "ru.ftl";
    "uk" => "Ukrainian", "Українська", "uk.ftl";
    "pl" => "Polish", "Polski", "pl.ftl";
    "cs" => "Czech", "Čeština", "cs.ftl";
    "sk" => "Slovak", "Slovenčina", "sk.ftl";
    "hu" => "Hungarian", "Magyar", "hu.ftl";
    "ro" => "Romanian", "Română", "ro.ftl";
    "bg" => "Bulgarian", "Български", "bg.ftl";
    "hr" => "Croatian", "Hrvatski", "hr.ftl";
    "sr" => "Serbian", "Српски", "sr.ftl";
    "sl" => "Slovenian", "Slovenščina", "sl.ftl";
    "lt" => "Lithuanian", "Lietuvių", "lt.ftl";
    "lv" => "Latvian", "Latviešu", "lv.ftl";
    "et" => "Estonian", "Eesti", "et.ftl";
    "fi" => "Finnish", "Suomi", "fi.ftl";
    "sv" => "Swedish", "Svenska", "sv.ftl";
    "da" => "Danish", "Dansk", "da.ftl";
    "nb" => "Norwegian", "Norsk", "nb.ftl";
    "nl" => "Dutch", "Nederlands", "nl.ftl";
    "de" => "German", "Deutsch", "de.ftl";
    "fr" => "French", "Français", "fr.ftl";
    "es" => "Spanish", "Español", "es.ftl";
    "pt" => "Portuguese", "Português", "pt.ftl";
    "it" => "Italian", "Italiano", "it.ftl";
    "ca" => "Catalan", "Català", "ca.ftl";
    "gl" => "Galician", "Galego", "gl.ftl";
    "eu" => "Basque", "Euskara", "eu.ftl";
    "af" => "Afrikaans", "Afrikaans", "af.ftl";
    "sw" => "Swahili", "Kiswahili", "sw.ftl";
    "ms" => "Malay", "Bahasa Melayu", "ms.ftl";
    "id" => "Indonesian", "Bahasa Indonesia", "id.ftl";
    "vi" => "Vietnamese", "Tiếng Việt", "vi.ftl";
    "th" => "Thai", "ไทย", "th.ftl";
    "ja" => "Japanese", "日本語", "ja.ftl";
    "ko" => "Korean", "한국어", "ko.ftl";
    "zh-CN" => "Chinese (Simplified)", "简体中文", "zh-CN.ftl";
    "zh-TW" => "Chinese (Traditional)", "繁體中文", "zh-TW.ftl";
    "ne" => "Nepali", "नेपाली", "ne.ftl";
}

/// Fluent bundles are not `Sync`, so each thread keeps its own leaked copy -
/// a few kilobytes, built once per thread.
fn bundles() -> &'static Vec<FluentBundle<FluentResource>> {
    std::thread_local! {
        static BUNDLES: &'static Vec<FluentBundle<FluentResource>> = Box::leak(Box::new(
            LANGUAGES
                .iter()
                .map(|language| {
                    let id: LanguageIdentifier = language.id.parse().unwrap_or_default();
                    let mut bundle = FluentBundle::new(vec![id]);
                    if let Ok(resource) = FluentResource::try_new(language.source.to_string()) {
                        let _ = bundle.add_resource(resource);
                    }
                    bundle
                })
                .collect()
        ));
    }
    BUNDLES.with(|bundles| *bundles)
}

static CURRENT: Mutex<usize> = Mutex::new(0);

/// Switch the catalog from a stored language id; unknown ids mean English.
pub fn apply(id: &str) {
    let index = LANGUAGES
        .iter()
        .position(|language| language.id.eq_ignore_ascii_case(id))
        .unwrap_or(0);
    if let Ok(mut current) = CURRENT.lock() {
        *current = index;
    }
}

fn index() -> usize {
    CURRENT.lock().map(|index| *index).unwrap_or(0)
}

fn language() -> &'static Language {
    LANGUAGES.get(index()).unwrap_or(&LANGUAGES[0])
}

/// The stored id of the current language.
pub fn id() -> &'static str {
    language().id
}

/// The English name of the current language.
pub fn label() -> &'static str {
    language().label
}

/// The current language's own name.
pub fn native() -> &'static str {
    language().native
}

/// Translate a message id; missing messages stay English.
pub fn t(id: &'static str) -> &'static str {
    let all = bundles();
    all.get(index())
        .and_then(|bundle| message(bundle, id))
        .or_else(|| all.first().and_then(|bundle| message(bundle, id)))
        .unwrap_or(id)
}

/// The text of one message in a bundle, borrowed from the static bundle.
fn message(bundle: &'static FluentBundle<FluentResource>, id: &str) -> Option<&'static str> {
    let pattern = bundle.get_message(id)?.value()?;
    let mut errors = Vec::new();
    match bundle.format_pattern(pattern, None, &mut errors) {
        std::borrow::Cow::Borrowed(text) => Some(text),
        std::borrow::Cow::Owned(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translations_fall_back_to_english() {
        apply("en");
        assert_eq!(t("page-dashboard"), "Dashboard");
        apply("bn");
        assert_eq!(t("page-dashboard"), "ড্যাশবোর্ড");
        // A message a language does not have stays in English.
        assert_eq!(t("no-such-message"), "no-such-message");
        assert_eq!(id(), "bn");
        apply("en");
    }

    #[test]
    fn every_language_parses() {
        for language in LANGUAGES {
            let resource = FluentResource::try_new(language.source.to_string());
            assert!(resource.is_ok(), "{} has a broken .ftl file", language.id);
        }
    }
}
