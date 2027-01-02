//! Case- and accent-insensitive matching for search fields, with a map back to the original text
//! for highlighting.
//!
//! [`Folder::fold`] turns text into a search key: compatibility forms decomposed (`ﬁ` → `fi`,
//! full-width `Ａ` → `a`, `㎏` → `kg`), lower case, `ß` → `ss`, final `ς` → `σ`, and with accents
//! ignored (the default) combining accents, Hebrew points and Arabic vowel marks dropped and the
//! few letters with built-in strokes mapped to their base (`ø`, `ł`, `đ`, `ı`, `æ` → `ae`), and
//! Persian letter forms mapped to the Arabic ones (`ک` → `ك`, `ی` → `ي`, `ة` → `ه`). Decimal
//! digits of every script fold to ASCII (`١٢` → `12`). Invisible format characters (soft
//! hyphens, zero-width joiners, bidi isolates) are dropped too.
//!
//! Dotted and dotless i follow the locale when accents count. In Turkish and Azerbaijani, `I`
//! folds to `ı` and `İ` to `i`; elsewhere both fold to `i` and `ı` stays a letter of its own.
//! Ignoring accents, all four fold to `i`, so `istanbul` finds `İSTANBUL` and `irmak` finds
//! `IRMAK` and `ırmak`. Plain `str::to_lowercase` follows no locale and turns `İ` into `i` plus a
//! combining dot, which nothing typed would match.
//!
//! The Turkish i handling and sigma folding come from `PdfCraft`'s `fold_case` (snipeTR,
//! nevicia2010-hub).

use std::ops::Range;

use icu_normalizer::DecomposingNormalizerBorrowed;
use icu_properties::props::{GraphemeExtend, HangulSyllableType};
use icu_properties::{CodePointMapData, CodePointSetData};

use crate::scripts::{Direction, direction};

/// `text` in upper case for display: [`str::to_uppercase`], with Georgian left as written. Georgian has no capitals in
/// ordinary writing, and Unicode maps Mkhedruli (`U+10D0`..) to Mtavruli (`U+1C90`..), a display style that many Georgian
/// fonts lack, so it would draw as boxes. Every other character, including one that grows (`ß` to `SS`), goes to upper
/// case as `str::to_uppercase` does it.
pub fn to_display_upper(text: &str) -> String {
    let mut upper = String::with_capacity(text.len());
    text.chars().for_each(|c| push_display_upper(&mut upper, c));
    upper
}

fn push_display_upper(out: &mut String, c: char) {
    if c.to_uppercase().all(|u| ('\u{1C90}'..='\u{1CBF}').contains(&u)) {
        out.push(c);
    } else {
        out.extend(c.to_uppercase());
    }
}

/// Folds text for one locale. Cheap to build and copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Folder {
    turkic: bool,
    accents: bool,
    rtl: bool,
}

impl Folder {
    /// Case- and accent-insensitive folding for `locale`, a language code such as `tr`, `pt-br`
    /// or `zh-hant` (any case, `-` or `_`).
    pub fn new(locale: &str) -> Folder {
        let language = locale.split(['-', '_', '.', '@']).next().unwrap_or_default();
        Folder {
            turkic: language.eq_ignore_ascii_case("tr") || language.eq_ignore_ascii_case("az"),
            accents: false,
            rtl: direction(locale) == Direction::Rtl,
        }
    }

    /// Accents count: `é` no longer matches `e`, and a match can't end on a letter whose accent it
    /// leaves out.
    pub fn keep_accents(self) -> Folder {
        Folder { accents: true, ..self }
    }

    /// Whether the locale is Turkic (`tr`, `az`): `I` folds to `ı` and `İ` to `i`.
    pub fn turkic(&self) -> bool {
        self.turkic
    }

    /// `text` in upper case for the folder's locale, as [`to_display_upper`] does: in a Turkic locale `i` maps to `İ` and `ı`
    /// to `I` first.
    pub fn to_upper(&self, text: &str) -> String {
        if !self.turkic() {
            return to_display_upper(text);
        }
        let mut upper = String::with_capacity(text.len());
        for c in text.chars() {
            match c {
                'i' => upper.push('İ'),
                'ı' => upper.push('I'),
                other => push_display_upper(&mut upper, other),
            }
        }
        upper
    }

    /// Whether the locale writes right to left, by its main script ([`direction`]); a locale with no script data is
    /// left to right.
    pub(crate) fn rtl(&self) -> bool {
        self.rtl
    }

    /// `s` folded, with the map back to `s`.
    pub fn fold(&self, s: &str) -> Folded {
        let nfkd = DecomposingNormalizerBorrowed::new_nfkd();
        let extend = CodePointSetData::new::<GraphemeExtend>();
        let hangul = CodePointMapData::<HangulSyllableType>::new();
        let mut text = String::with_capacity(s.len());
        let mut starts = Vec::new();
        // A cluster is a character and the combining marks after it, folded and mapped as one;
        // conjoining jamo that spell one syllable are one cluster too.
        let mut cluster_start = 0;
        let mut chars = s.char_indices();
        let mut prev = chars.next().map(|(_, c)| hangul.get(c));
        for (i, c) in chars {
            let kind = hangul.get(c);
            if !extend.contains(c) && !prev.is_some_and(|p| continues_syllable(p, kind)) {
                starts.push((text.len(), cluster_start));
                self.fold_cluster(&nfkd.normalize(&s[cluster_start..i]), &mut text);
                cluster_start = i;
            }
            prev = Some(kind);
        }
        if !s.is_empty() {
            starts.push((text.len(), cluster_start));
            self.fold_cluster(&nfkd.normalize(&s[cluster_start..]), &mut text);
        }
        starts.push((text.len(), s.len()));
        Folded { text, starts }
    }

    /// `s` folded, without the map: a key to compare or store.
    pub fn key(&self, s: &str) -> String {
        self.fold(s).text
    }

    /// Whether `haystack` contains `needle`, both folded.
    pub fn contains(&self, haystack: &str, needle: &str) -> bool {
        self.fold(haystack).find(&self.fold(needle)).is_some()
    }

    /// One cluster, already in NFKD.
    fn fold_cluster(self, cluster: &str, out: &mut String) {
        let mut chars = cluster.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                // `İ` decomposes to `I` and a combining dot above: the dot of a lower-case `i`.
                'I' if chars.peek() == Some(&'\u{307}') => {
                    chars.next();
                    out.push('i');
                }
                'I' if self.turkic && self.accents => out.push('ı'),
                // Persian heh with hamza above (ۀ) decomposes to ae (ە) and hamza.
                '\u{6D5}' if !self.accents && chars.peek() == Some(&'\u{654}') => {
                    chars.next();
                    out.push('ه');
                }
                'ß' | 'ẞ' => out.push_str("ss"),
                c if let Some(d) = ascii_digit(c) => out.push(d),
                'Σ' | 'σ' | 'ς' => out.push('σ'),
                c if ignorable(c) || (!self.accents && accent(c)) => {}
                c => {
                    for l in c.to_lowercase() {
                        match base_letter(l) {
                            Some(base) if !self.accents => out.push_str(base),
                            _ => out.push(l),
                        }
                    }
                }
            }
        }
    }
}

/// The base of a lower-case letter whose diacritic is built in rather than combining, and the
/// Arabic form of a letter that Persian and Urdu write differently: keheh (ک) is kaf (ك), Farsi
/// yeh (ی) and alef maksura (ى) are yeh (ي), teh marbuta (ة) is heh (ه), alef wasla (ٱ) is alef.
fn base_letter(c: char) -> Option<&'static str> {
    Some(match c {
        'ک' => "ك",
        'ی' | 'ى' => "ي",
        'ة' => "ه",
        'ٱ' => "ا",
        'ı' => "i",
        'ø' => "o",
        'ł' => "l",
        'đ' => "d",
        'ħ' => "h",
        'ŧ' => "t",
        'æ' => "ae",
        'œ' => "oe",
        _ => return None,
    })
}

/// Invisible characters that only steer layout: soft hyphen, Arabic letter mark, the kashida
/// that stretches Arabic words, Mongolian variation selectors, zero-width space and joiners, direction marks, embeddings and isolates,
/// word joiner, variation selectors, byte order mark and tags.
fn ignorable(c: char) -> bool {
    matches!(c,
        '\u{AD}' | '\u{61C}' | '\u{640}' | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{E0000}'..='\u{E0FFF}')
}

/// Marks that searching without accents ignores: Latin, Greek and Cyrillic combining diacritics,
/// Hebrew points and cantillation, Arabic vowel marks.
/// Kana voicing marks, Indic and Thai vowel signs are letters' parts, not accents, and stay.
fn accent(c: char) -> bool {
    matches!(c,
        '\u{300}'..='\u{36F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}'
        | '\u{FE20}'..='\u{FE2F}'
        | '\u{591}'..='\u{5BD}' | '\u{5BF}' | '\u{5C1}' | '\u{5C2}' | '\u{5C4}' | '\u{5C5}' | '\u{5C7}'
        | '\u{610}'..='\u{61A}' | '\u{64B}'..='\u{65F}' | '\u{670}' | '\u{6D6}'..='\u{6DC}'
        | '\u{6DF}'..='\u{6E4}' | '\u{6E7}' | '\u{6E8}' | '\u{6EA}'..='\u{6ED}')
}

/// The first code point of each run of ten Unicode decimal digits (general category Nd), Unicode
/// 16.0.
const ZEROS: [u32; 76] = [
    0x30, 0x660, 0x6F0, 0x7C0, 0x966, 0x9E6, 0xA66, 0xAE6, 0xB66, 0xBE6, 0xC66, 0xCE6, 0xD66, 0xDE6, 0xE50, 0xED0, 0xF20, 0x1040, 0x1090, 0x17E0,
    0x1810, 0x1946, 0x19D0, 0x1A80, 0x1A90, 0x1B50, 0x1BB0, 0x1C40, 0x1C50, 0xA620, 0xA8D0, 0xA900, 0xA9D0, 0xA9F0, 0xAA50, 0xABF0, 0xFF10, 0x104A0,
    0x10D30, 0x10D40, 0x11066, 0x110F0, 0x11136, 0x111D0, 0x112F0, 0x11450, 0x114D0, 0x11650, 0x116C0, 0x116D0, 0x116DA, 0x11730, 0x118E0, 0x11950,
    0x11BF0, 0x11C50, 0x11D50, 0x11DA0, 0x11F50, 0x16130, 0x16A60, 0x16AC0, 0x16B50, 0x16D70, 0x1CCF0, 0x1D7CE, 0x1D7D8, 0x1D7E2, 0x1D7EC, 0x1D7F6,
    0x1E140, 0x1E2F0, 0x1E4F0, 0x1E5F1, 0x1E950, 0x1FBF0,
];

/// A decimal digit of any script as its ASCII digit: `١٢` and `१२` search as `12`.
fn ascii_digit(c: char) -> Option<char> {
    let c = u32::from(c);
    let zero = match ZEROS.binary_search(&c) {
        Ok(i) => ZEROS.get(i),
        Err(i) => ZEROS.get(i.checked_sub(1)?),
    }?;
    let value = c - zero;
    if value < 10 { char::from_digit(value, 10) } else { None }
}

/// Whether a conjoining jamo of kind `next` continues the syllable a character of kind `prev`
/// ends: a vowel after a leading consonant, a final consonant after a vowel or an open syllable
/// (`가` and `ᆨ` spell `각`).
fn continues_syllable(prev: HangulSyllableType, next: HangulSyllableType) -> bool {
    matches!(
        (prev, next),
        (HangulSyllableType::LeadingJamo, HangulSyllableType::VowelJamo)
            | (HangulSyllableType::VowelJamo | HangulSyllableType::LVSyllable, HangulSyllableType::TrailingJamo)
    )
}

/// For each prefix of `n`, the length of its longest proper prefix that is also its suffix: the
/// Knuth-Morris-Pratt failure links.
fn prefix_links(n: &[u8]) -> Vec<usize> {
    let mut links = vec![0; n.len()];
    let mut k = 0;
    for i in 1..n.len() {
        while k > 0 && n[k] != n[i] {
            k = links[k - 1];
        }
        if n[k] == n[i] {
            k += 1;
        }
        links[i] = k;
    }
    links
}

// Each step of `Folded::matches` through the haystack on this thread: one per byte read and one
// per failure link followed.
#[cfg(test)]
std::thread_local! {
    static SEARCH_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[inline]
fn count_search_step() {
    #[cfg(test)]
    SEARCH_STEPS.with(|steps| steps.set(steps.get().saturating_add(1)));
}

/// Folded text and where each part came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folded {
    text: String,
    /// One (folded offset, source offset) per source cluster, in order, then both lengths. A
    /// cluster folds to the text up to the next entry's folded offset, possibly none.
    starts: Vec<(usize, usize)>,
}

impl Folded {
    /// The folded text.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The source byte range that folded bytes `range` came from, widened to whole source
    /// characters with their accents: `ss` in the folding of `Straße` maps back to `ß`, `e` in
    /// that of `é` to the whole `é`. An empty range maps to an empty one.
    pub fn source_range(&self, range: Range<usize>) -> Range<usize> {
        // The last cluster starting at or before `at` is the one holding it: clusters that fold to
        // nothing share their offset with the next one.
        let cluster = |at: usize| self.starts.partition_point(|&(f, _)| f <= at).saturating_sub(1);
        if range.is_empty() {
            let s = self.starts[cluster(range.start)].1;
            return s..s;
        }
        let first = cluster(range.start);
        let last = cluster(range.end - 1);
        self.starts[first].1..self.starts[(last + 1).min(self.starts.len() - 1)].1
    }

    /// The first match of `needle` (folded the same way), as a byte range of the source text.
    /// An empty needle matches at the start.
    pub fn find(&self, needle: &Folded) -> Option<Range<usize>> {
        self.matches(needle).next()
    }

    /// Every non-overlapping match of `needle` (folded the same way), as byte ranges of the
    /// source text. A match may start or end inside an expansion (`ss` of `ß`, `fi` of `ﬁ`) but
    /// not leave out a mark that follows a letter, so `re` doesn't match `ré` when accents count.
    pub fn matches<'a>(&'a self, needle: &'a Folded) -> impl Iterator<Item = Range<usize>> + 'a {
        let extend = CodePointSetData::new::<GraphemeExtend>();
        let hangul = CodePointMapData::<HangulSyllableType>::new();
        // The vowel and final consonant of a decomposed Hangul syllable continue it, like a mark,
        // but only inside one source cluster: standalone jamo (`ㅋㅠ`, `ㅠㅠ`) are letters.
        let starts_mark = move |at: usize| {
            let Some(c) = self.text[at..].chars().next() else { return false };
            if extend.contains(c) {
                return true;
            }
            let inside = self.starts.binary_search_by_key(&at, |&(f, _)| f).is_err();
            inside && self.text[..at].chars().next_back().is_some_and(|p| continues_syllable(hangul.get(p), hangul.get(c)))
        };
        // Every occurrence, overlapping ones included, is found in one left-to-right pass, so a
        // run of occurrences turned down at a mark doesn't search the needle again from each
        // one. Both texts are UTF-8, so a byte match starts and ends on character boundaries.
        let n = needle.text.as_bytes();
        let hay = self.text.as_bytes();
        let links = prefix_links(n);
        let (mut at, mut k) = (0, 0);
        let mut done = false;
        std::iter::from_fn(move || {
            if done {
                return None;
            }
            if n.is_empty() {
                done = true;
                return Some(0..0);
            }
            while let Some(&b) = hay.get(at) {
                count_search_step();
                while k > 0 && n[k] != b {
                    count_search_step();
                    k = links[k - 1];
                }
                if n[k] == b {
                    k += 1;
                }
                at += 1;
                if k == n.len() {
                    let (start, end) = (at - k, at);
                    // A mark at the very start of the text follows no letter.
                    if (start == 0 || !starts_mark(start)) && !starts_mark(end) {
                        k = 0;
                        return Some(self.source_range(start..end));
                    }
                    k = links[k - 1];
                }
            }
            done = true;
            None
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn occurrences_turned_down_at_a_mark_are_not_searched_again() {
        // Every occurrence of the needle ends just before an accent, except the one at the end:
        // each is turned down, and the next one overlaps it.
        let f = Folder::new("en").keep_accents();
        let haystack = format!("{}a", "a\u{301}".repeat(100_000));
        let needle = format!("{}a", "a\u{301}".repeat(50_000));
        let folded = f.fold(&haystack);
        let folded_needle = f.fold(&needle);
        SEARCH_STEPS.with(|steps| steps.set(0));
        let found = folded.find(&folded_needle);
        assert_eq!(found, Some(haystack.len() - needle.len()..haystack.len()));
        // One pass reads each haystack byte once and follows at most as many links as it read
        // bytes; searching again from each turned-down occurrence rereads the needle each time.
        let steps = SEARCH_STEPS.with(std::cell::Cell::get);
        let bound = 2 * folded.as_str().len();
        assert!(steps <= bound, "{steps} search steps for a {}-byte haystack", folded.as_str().len());
    }
    #[test]
    fn source_ranges_round_trip() {
        let f = Folder::new("de");
        for s in ["Straße", "ﬃ Ａ", "e\u{301}\u{AD}x", "", "İı", "\u{301}a"] {
            let folded = f.fold(s);
            let text = folded.as_str();
            // A leading mark folds to nothing and has no part in any match.
            let whole = if s.starts_with('\u{301}') { 2..s.len() } else { 0..s.len() };
            assert_eq!(folded.source_range(0..text.len()), whole, "{s:?}");
            // Every folded character maps to a non-empty source range that folds back to text
            // containing it.
            for (i, c) in text.char_indices() {
                let r = folded.source_range(i..i + c.len_utf8());
                assert!(!r.is_empty() && f.key(&s[r.clone()]).contains(c), "{s:?} {i} {r:?}");
            }
        }
    }

    #[test]
    fn folding_is_idempotent() {
        // A folded query folds to itself, so a stored key can be searched with a fresh fold.
        for locale in ["en", "tr"] {
            for f in [Folder::new(locale), Folder::new(locale).keep_accents()] {
                for c in ('\0'..='\u{FFFF}').chain('\u{1D400}'..='\u{1D7FF}') {
                    let once = f.key(c.encode_utf8(&mut [0; 4]));
                    assert_eq!(f.key(&once), once, "{locale} {:?} U+{:04X}", f, c as u32);
                }
            }
        }
    }

    #[test]
    fn turkish_and_azerbaijani_keep_the_dotted_and_dotless_i_pairs_apart() {
        assert!(!Folder::new("en").turkic());
        for locale in ["tr", "az", "tr-TR", "AZ_az"] {
            let f = Folder::new(locale).keep_accents();
            assert!(f.turkic(), "{locale}");
            // Dotless: `I` is the capital of `ı`, not of `i`.
            assert_eq!(f.key("I"), f.key("ı"), "{locale}");
            assert_ne!(f.key("I"), f.key("i"), "{locale}");
            assert!(f.contains("IRMAK", "ırmak"), "{locale}");
            assert!(!f.contains("IRMAK", "irmak"), "{locale}");
            // Dotted: `İ`, precomposed or as `I` and a combining dot, is the capital of `i`.
            for dotted in ["İ", "I\u{307}"] {
                assert_eq!(f.key(dotted), f.key("i"), "{locale} {dotted:?}");
                assert_ne!(f.key(dotted), f.key("ı"), "{locale} {dotted:?}");
                assert!(f.contains(&format!("{dotted}STANBUL"), "istanbul"), "{locale} {dotted:?}");
                assert!(!f.contains(&format!("{dotted}STANBUL"), "ıstanbul"), "{locale} {dotted:?}");
            }
        }
    }

    #[test]
    fn turkish_upper_case_keeps_the_dotted_i() {
        // In a Turkic locale `i` keeps its dot as `İ` and `ı` becomes the dotless `I`; elsewhere both become `I`.
        let word = "Altyazılar ve Grafikler";
        for locale in ["tr", "az-AZ"] {
            let upper = Folder::new(locale).to_upper(word);
            assert_eq!(upper.matches('İ').count(), word.matches('i').count(), "{locale} {upper}");
            assert_eq!(upper.matches('I').count(), word.matches('ı').count(), "{locale} {upper}");
            assert!(!upper.chars().any(char::is_lowercase), "{locale} {upper}");
        }
        let english = Folder::new("en").to_upper(word);
        assert!(!english.contains('İ'), "{english}");
        assert_eq!(english.matches('I').count(), word.matches(['i', 'ı']).count(), "{english}");
    }

    #[test]
    fn upper_case_keeps_georgian_as_written() {
        // Mkhedruli would become Mtavruli (U+1C90..), which many Georgian fonts do not draw; the rest goes to capitals.
        let text = "Straße ფაილი ﬁle 12 ა";
        assert_eq!(to_display_upper(text), "STRASSE ფაილი FILE 12 ა");
        for locale in ["en", "ka", "tr"] {
            let upper = Folder::new(locale).to_upper(text);
            assert!(!upper.chars().any(|c| ('\u{1C90}'..='\u{1CBF}').contains(&c)), "{locale} {upper}");
            assert!(upper.contains("ფაილი ") && upper.starts_with("STRASSE"), "{locale} {upper}");
        }
    }
}
