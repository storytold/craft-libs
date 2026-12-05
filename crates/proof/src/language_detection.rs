//! Script-based proofing language detection, ported and adapted from WordCraft #5274.

use std::ops::Range;

use unicode_script::UnicodeScript;

/// Scripts relevant to proofing-language detection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Script {
    /// Latin letters.
    Latin,
    /// Cyrillic letters.
    Cyrillic,
    /// A script for which this detector does not assign a language.
    Other,
}

/// A letter or combining mark extending a word beside an edit.
pub fn is_word_character(c: char) -> bool {
    c.is_alphabetic() || c.script() == unicode_script::Script::Inherited
}

fn script_of(c: char) -> Script {
    match c.script() {
        unicode_script::Script::Latin => Script::Latin,
        unicode_script::Script::Cyrillic => Script::Cyrillic,
        _ => Script::Other,
    }
}

#[derive(Clone, Copy)]
enum CyrillicLetter {
    Russian,
    Ukrainian,
    Belarusian,
    SharedI,
    Candidates(&'static [&'static str]),
}

/// Shared letter evidence; unknown Cyrillic letters have no safe default-language candidate.
fn cyrillic_letter(c: char) -> Option<CyrillicLetter> {
    use CyrillicLetter::*;
    Some(match c.to_lowercase().next().unwrap_or(c) {
        'ї' | 'є' | 'ґ' => Ukrainian,
        'ў' => Belarusian,
        'і' => SharedI,
        'ђ' | 'ћ' => Candidates(&["sr"]),
        'ѓ' | 'ѕ' | 'ќ' => Candidates(&["mk"]),
        'ј' | 'љ' | 'њ' | 'џ' => Candidates(&["sr", "mk"]),
        'ә' | 'қ' | 'ұ' => Candidates(&["kk"]),
        'ғ' => Candidates(&["kk", "tg"]),
        'ң' | 'ө' | 'ү' => Candidates(&["kk", "ky", "mn"]),
        'һ' => Candidates(&["kk", "mn"]),
        'ҷ' | 'ҳ' | 'ӯ' | 'ӣ' => Candidates(&["tg"]),
        'а'..='я' | 'ё' => Russian,
        _ if script_of(c) == Script::Cyrillic => Candidates(&[]),
        _ => return None,
    })
}

/// Reuse proofing's existing aliases rather than keeping another ISO 639 alias table.
fn primary_language(tag: &str) -> String {
    let primary = tag.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
    let known = crate::ProofLang::from_tag(Some(&primary)).code();
    if !known.is_empty() {
        return known.to_string();
    }
    match primary.as_str() {
        "ukr" => "uk",
        "bel" => "be",
        "srp" => "sr",
        "mkd" | "mac" => "mk",
        "kaz" => "kk",
        "kir" => "ky",
        "mon" => "mn",
        "tgk" => "tg",
        _ => return primary,
    }
    .to_string()
}

/// The script a language tag is written in: an explicit script subtag (`sr-Latn`) wins over the
/// language's usual script. `None` for a language this table doesn't know.
pub fn script_for_language(tag: &str) -> Option<Script> {
    let mut parts = tag.split(['-', '_']);
    let primary = primary_language(parts.next()?);
    if let Some(script) = parts.next().filter(|p| primary.len() > 1 && crate::lang::is_script(p)) {
        return Some(proofing_script(&script.to_ascii_lowercase()));
    }
    if let Some(script) = crate::lang::default_script(&primary) {
        return Some(proofing_script(script));
    }
    Some(match primary.as_str() {
        "el" | "ar" | "fa" | "ur" | "ps" | "sd" | "ug" | "he" | "yi" | "th" | "ko" | "ja" | "hi" | "gu" => Script::Other,
        "en" | "pl" | "pt" | "it" | "cs" | "id" | "in" | "es" | "de" | "fr" | "nl" | "da" | "sv" | "nb" | "nn" | "no" | "fi" | "et" | "lv" | "lt"
        | "hu" | "sk" | "sl" | "vi" | "is" | "ga" | "cy" | "mt" | "sw" | "ca" | "eu" | "gl" | "af" | "fil" => Script::Latin,
        _ => return None,
    })
}

fn proofing_script(script: &str) -> Script {
    match script {
        "latn" => Script::Latin,
        "cyrl" => Script::Cyrillic,
        _ => Script::Other,
    }
}

/// Language-specific letters constrain candidates; shared і alone does not identify Ukrainian.
#[derive(Default)]
struct Evidence {
    uk: bool,
    be: bool,
    shared_i: bool,
    other: bool,
    candidates: Option<Vec<&'static str>>,
}

impl Evidence {
    /// Collect the Cyrillic letters in `text` that point at, or rule out, particular languages.
    fn of(text: &str) -> Self {
        let mut e = Self::default();
        for c in text.chars().filter(|c| c.is_alphabetic()) {
            match cyrillic_letter(c) {
                Some(CyrillicLetter::Ukrainian) => e.uk = true,
                Some(CyrillicLetter::Belarusian) => e.be = true,
                Some(CyrillicLetter::SharedI) => e.shared_i = true,
                Some(CyrillicLetter::Candidates(tags)) => {
                    e.other = true;
                    if let Some(candidates) = &mut e.candidates {
                        candidates.retain(|t| tags.contains(t));
                    } else {
                        e.candidates = Some(tags.to_vec());
                    }
                }
                _ => {}
            }
        }
        e
    }
    /// Whether `tag` agrees with every piece of evidence: a Ukrainian letter rules out Russian, etc.
    fn permits(&self, tag: &str) -> bool {
        let primary = primary_language(tag);
        (!self.uk || primary == "uk")
            && (!self.be || primary == "be")
            && (!self.shared_i || matches!(primary.as_str(), "uk" | "be" | "kk"))
            && self.candidates.as_ref().is_none_or(|tags| tags.contains(&primary.as_str()))
    }
    /// The language the letters alone identify, when only Ukrainian or only Belarusian ones occur.
    fn certain(&self) -> Option<&'static str> {
        match (self.uk, self.be, self.other) {
            (true, false, false) => Some("uk-UA"),
            (false, true, false) => Some("be-BY"),
            _ => None,
        }
    }
}

/// The tag for a span of `script`, or `None` to leave it as it is.
///
/// Latin: a compatible existing tag, else the Latin editing language, else `en-US`. Cyrillic: a
/// compatible existing tag, else the Cyrillic editing language, else the first installed
/// dictionary the evidence permits, else the language the letters identify, else `ru-RU`;
/// contradicting or unidentifiable evidence keeps the original tag.
fn choose(e: &Evidence, script: Script, explicit: Option<&str>, editing: Option<&str>, installed: &[String]) -> Option<String> {
    let explicit = explicit.and_then(crate::lang::normalize_tag);
    let editing = editing.and_then(crate::lang::normalize_tag);
    match script {
        Script::Latin => explicit
            .filter(|t| script_for_language(t).is_none_or(|s| s == script))
            .or_else(|| editing.filter(|t| script_for_language(t) == Some(script)))
            .or_else(|| Some("en-US".into())),
        Script::Cyrillic => {
            if e.uk && e.be {
                return None;
            }
            explicit
                .filter(|t| script_for_language(t).is_none_or(|s| s == script) && e.permits(t))
                .or_else(|| editing.filter(|t| script_for_language(t) == Some(script) && e.permits(t)))
                .or_else(|| installed.iter().find(|t| e.permits(t)).cloned())
                .or_else(|| e.certain().map(str::to_string))
                .or_else(|| (!e.shared_i && !e.other).then(|| "ru-RU".into()))
        }
        _ => None,
    }
}

/// Partition at strong-script changes. Neutral characters follow the preceding strong letter;
/// leading neutrals follow the first one. Unsupported letters delimit spans but keep their tag.
fn script_ranges(text: &str) -> Vec<(Range<usize>, Script)> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut current = None;
    for (off, c) in text.char_indices().filter(|(_, c)| c.is_alphabetic() && c.script() != unicode_script::Script::Inherited) {
        let script = script_of(c);
        if let Some(previous) = current
            && previous != script
        {
            out.push((start..off, previous));
            start = off;
        }
        current = Some(script);
    }
    if let Some(script) = current {
        out.push((start..text.len(), script));
    }
    out
}

/// One contiguous span and the evidence to use for its language, even across formatting runs.
pub struct Span {
    /// UTF-8 byte range in the input text.
    pub range: Range<usize>,
    script: Script,
    evidence: Evidence,
}

impl Span {
    /// Select a tag given the current tag, editing language and installed Cyrillic dictionaries.
    /// Returns `None` if the script is unsupported or the evidence gives no safe choice.
    pub fn language(&self, current: Option<&str>, editing: Option<&str>, installed: &[String]) -> Option<String> {
        choose(&self.evidence, self.script, current, editing, installed)
    }
}

/// Split text at script changes, collecting language evidence once per Cyrillic span.
///
/// Pass only text eligible for proofing. Call separately for ranges separated by excluded text.
pub fn spans(text: &str) -> impl Iterator<Item = Span> + '_ {
    script_ranges(text).into_iter().map(|(range, script)| {
        let evidence = if script == Script::Cyrillic { Evidence::of(text.get(range.clone()).unwrap_or_default()) } else { Evidence::default() };
        Span { range, script, evidence }
    })
}

/// Installed Cyrillic Hunspell pairs, including languages not yet connected to proofing.
/// The order is search-directory priority, then BCP 47 tag. Discovery does not load a dictionary
/// or imply spelling support. Cached until the dictionaries setting/generation changes.
pub fn installed_cyrillic_languages() -> Vec<String> {
    use std::sync::Mutex;
    static CACHE: Mutex<Option<(u64, Vec<String>)>> = Mutex::new(None);
    let generation = crate::dictionary_generation();
    let mut cache = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((previous, tags)) = &*cache
        && *previous == generation
    {
        return tags.clone();
    }
    let tags = discover_cyrillic_languages();
    *cache = Some((generation, tags.clone()));
    tags
}

fn discover_cyrillic_languages() -> Vec<String> {
    if cfg!(target_arch = "wasm32") {
        return Vec::new();
    }
    const TAGS: &[(&str, &str)] = &[
        ("be-BY", "be_BY"),
        ("bg-BG", "bg_BG"),
        ("kk-KZ", "kk_KZ"),
        ("ky-KG", "ky_KG"),
        ("mk-MK", "mk_MK"),
        ("mn-MN", "mn_MN"),
        ("ru-RU", "ru_RU"),
        ("sr-RS", "sr_RS"),
        ("tg-TJ", "tg_TJ"),
        ("uk-UA", "uk_UA"),
    ];
    let extensions: Vec<String> = TAGS.iter().flat_map(|(_, name)| crate::hunspell::search::lo_ext_dirs(name)).collect();
    let mut found = Vec::new();
    for dir in crate::hunspell::search_dirs(Some(&extensions)) {
        for &(tag, name) in TAGS {
            let primary = name.split('_').next().unwrap_or(name);
            if !found.iter().any(|t| t == tag) && crate::hunspell::find_in(&dir, &[name, &name.replace('_', "-"), primary]).is_some() {
                found.push(tag.to_string());
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    /// [`choose`] for Cyrillic `text` with the given existing tag, editing language and dictionaries.
    fn choice(text: &str, explicit: Option<&str>, editing: Option<&str>, installed: &[&str]) -> Option<String> {
        choose(&Evidence::of(text), Script::Cyrillic, explicit, editing, &installed.iter().map(|t| t.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn spans_stay_on_utf8_edges_and_attach_neutral_text() {
        let text = "(café 123 русский! 日本語) end";
        let actual: Vec<_> = spans(text).map(|span| (&text[span.range.clone()], span.language(None, None, &[]))).collect();
        assert_eq!(
            actual,
            [("(café 123 ", Some("en-US".into())), ("русский! ", Some("ru-RU".into())), ("日本語) ", None), ("end", Some("en-US".into()))]
        );
        assert!(spans(" 123 ! 😀").next().is_none());
        assert_eq!(spans("до\u{0483}м").next().unwrap().language(None, None, &[]).as_deref(), Some("ru-RU"));
    }

    #[test]
    fn cyrillic_choice_uses_compatible_tag_editing_language_dictionaries_then_fallback() {
        assert_eq!(choice("дом", Some("bg-BG"), Some("uk-UA"), &["ru-RU"]), Some("bg-BG".into()));
        assert_eq!(choice("дом", Some("en-US"), Some("uk-UA"), &["ru-RU"]), Some("uk-UA".into()));
        assert_eq!(choice("дом", Some("en-US"), Some("en-GB"), &["uk-UA", "ru-RU"]), Some("uk-UA".into()));
        assert_eq!(choice("дом", None, None, &[]), Some("ru-RU".into()));
        assert_eq!(choice("їжа", Some("ru-RU"), Some("ru-RU"), &["ru-RU"]), Some("uk-UA".into()));
        assert_eq!(choice("слоў", Some("ru-RU"), None, &[]), Some("be-BY".into()));
        assert_eq!(choice("і", Some("en-US"), None, &[]), None);
        assert_eq!(choice("і", Some("en-US"), Some("be-BY"), &[]), Some("be-BY".into()));
        assert_eq!(choice("ўї", Some("en-US"), None, &["ru-RU"]), None);
        assert_eq!(choice("қазақ", Some("en-US"), None, &["ru-RU"]), None);
    }
    #[test]
    fn latin_keeps_existing_language_and_region() {
        for tag in ["en-GB", "pl-PL", "es-UY"] {
            assert_eq!(choose(&Evidence::default(), Script::Latin, Some(tag), Some("ru-RU"), &[]).as_deref(), Some(tag));
        }
        assert_eq!(choose(&Evidence::default(), Script::Latin, Some("ru-RU"), Some("pl-PL"), &[]).as_deref(), Some("pl-PL"));
    }
    #[test]
    fn explicit_script_subtags_are_respected() {
        assert_eq!(script_for_language("sr-Latn-RS"), Some(Script::Latin));
        assert_eq!(script_for_language("sr-Cyrl-RS"), Some(Script::Cyrillic));
        assert_eq!(choose(&Evidence::default(), Script::Latin, Some("sr-Latn-RS"), None, &[]).as_deref(), Some("sr-Latn-RS"));
    }
    #[test]
    fn aliases_and_unknown_latin_tags_are_preserved() {
        for tag in ["pol", "por", "ita", "hrv", "tur", "ces", "cze", "ind", "spa", "deu", "ger", "ca", "fil", "zz"] {
            assert_eq!(choose(&Evidence::default(), Script::Latin, Some(tag), None, &[]).as_deref(), Some(tag));
        }
        assert_eq!(choice("дом", Some("rus"), Some("uk-UA"), &[]).as_deref(), Some("rus"));
        assert_eq!(choice("саха", Some("sah-RU"), None, &[]).as_deref(), Some("sah-RU"));
        assert_eq!(choice("қазақ", Some("en-US"), Some("kk-KZ"), &[]).as_deref(), Some("kk-KZ"));
        assert_eq!(choice("ђак", Some("en-US"), None, &["sr-RS"]).as_deref(), Some("sr-RS"));
    }
}
