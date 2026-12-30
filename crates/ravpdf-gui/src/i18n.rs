//! Project Fluent localization bundles and Unicode Bidirectional Algorithm (UAX #9) support.
//!
//! Traceability:
//! - NFR-09.1 (Unicode throughout UI)
//! - NFR-09.2 (Externalized `.ftl` Fluent localization bundles)
//! - NFR-09.3 (RTL detection and UAX #9 bidi visual reordering for Arabic/Hebrew)
//! - NFR-09.5 (English default bundle + additional locale bundles)

use fluent_bundle::{FluentBundle, FluentResource};
use std::cell::RefCell;
use std::collections::HashMap;
use unic_langid::LanguageIdentifier;
use unicode_bidi::BidiInfo;

const FTL_EN_US: &str = include_str!("../locales/en-US.ftl");
const FTL_DE: &str = include_str!("../locales/de.ftl");
const FTL_FR: &str = include_str!("../locales/fr.ftl");
const FTL_ES: &str = include_str!("../locales/es.ftl");
const FTL_JA: &str = include_str!("../locales/ja.ftl");
const FTL_ZH_CN: &str = include_str!("../locales/zh-CN.ftl");
const FTL_AR: &str = include_str!("../locales/ar.ftl");

fn parse_bundle(locale_tag: &str, ftl_source: &'static str) -> FluentBundle<FluentResource> {
    let lang_id: LanguageIdentifier = locale_tag.parse().expect("valid BCP-47 locale tag");
    let mut bundle = FluentBundle::new(vec![lang_id]);
    bundle.set_use_isolating(false);
    let resource =
        FluentResource::try_new(ftl_source.to_string()).unwrap_or_else(|(partial, _errs)| partial);
    let _ = bundle.add_resource(resource);
    bundle
}

thread_local! {
    static BUNDLES: RefCell<Option<HashMap<&'static str, FluentBundle<FluentResource>>>> =
        const { RefCell::new(None) };
}

fn with_bundles<R>(f: impl FnOnce(&HashMap<&'static str, FluentBundle<FluentResource>>) -> R) -> R {
    BUNDLES.with(|cell| {
        let mut guard = cell.borrow_mut();
        let map = guard.get_or_insert_with(|| {
            let mut m = HashMap::new();
            m.insert("en-US", parse_bundle("en-US", FTL_EN_US));
            m.insert("de", parse_bundle("de", FTL_DE));
            m.insert("fr", parse_bundle("fr", FTL_FR));
            m.insert("es", parse_bundle("es", FTL_ES));
            m.insert("ja", parse_bundle("ja", FTL_JA));
            m.insert("zh-CN", parse_bundle("zh-CN", FTL_ZH_CN));
            m.insert("ar", parse_bundle("ar", FTL_AR));
            m
        });
        f(map)
    })
}

/// Returns whether a BCP-47 locale tag uses a right-to-left base direction (NFR-09.3).
pub fn is_rtl_locale(locale_tag: &str) -> bool {
    let base = locale_tag
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(base.as_str(), "ar" | "he" | "fa" | "ur")
}

/// Looks up a localized UI message via Project Fluent, falling back to `en-US` and then `key` (NFR-09.2, NFR-09.5).
pub fn translate(locale_tag: &str, key: &str) -> String {
    with_bundles(|map| {
        let lookup = |tag: &str| -> Option<String> {
            let bundle = map.get(tag)?;
            let msg = bundle.get_message(key)?;
            let pattern = msg.value()?;
            let mut errors = Vec::new();
            let value = bundle.format_pattern(pattern, None, &mut errors);
            Some(value.into_owned())
        };
        lookup(locale_tag)
            .or_else(|| lookup("en-US"))
            .unwrap_or_else(|| key.to_string())
    })
}

/// Reorders logical Unicode text into visual order using the Unicode Bidirectional Algorithm (UAX #9) (NFR-09.3).
pub fn reorder_bidi_visual(text: &str) -> String {
    let bidi_info = BidiInfo::new(text, None);
    let mut out = String::with_capacity(text.len());
    for (idx, para) in bidi_info.paragraphs.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let line = para.range.clone();
        out.push_str(&bidi_info.reorder_line(para, line));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fluent_bundles_translate_and_fallback() {
        assert_eq!(translate("en-US", "file"), "File");
        assert_eq!(translate("de", "bookmarks"), "Lesezeichen");
        assert_eq!(translate("fr", "search"), "Recherche");
        assert_eq!(translate("es", "tools"), "Herramientas");
        assert_eq!(translate("ja", "help"), "ヘルプ");
        assert_eq!(translate("zh-CN", "layers"), "图层");
        assert_eq!(translate("ar", "file"), "ملف");
        // Missing key falls back gracefully to key itself
        assert_eq!(
            translate("de", "nonexistent_key_xyz"),
            "nonexistent_key_xyz"
        );
        // Unknown locale falls back to en-US
        assert_eq!(translate("xx-ZZ", "file"), "File");
    }

    #[test]
    fn test_rtl_detection_and_bidi_reordering() {
        assert!(is_rtl_locale("ar"));
        assert!(is_rtl_locale("he-IL"));
        assert!(!is_rtl_locale("en-US"));
        assert!(!is_rtl_locale("fr"));

        let visual_ltr = reorder_bidi_visual("Hello RavPDF");
        assert_eq!(visual_ltr, "Hello RavPDF");

        let visual_rtl = reorder_bidi_visual("ملف PDF");
        assert!(!visual_rtl.is_empty());
        assert!(visual_rtl.contains("PDF"));
    }
}
