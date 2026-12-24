//! Vowel letters typed in parts: an independent vowel written as `અ` and a vowel sign (`અ` +
//! `ા`) instead of its own letter (`આ`). Many fonts draw both alike and text converted from older
//! fonts is full of them, but Unicode says not to use them (the Core Specification's tables of
//! vowel letters, chapter 12), and no dictionary lists a word spelled so. A script gives its
//! table: Gujarati's and Devanagari's are here.

/// Sequences a script's text should not use, each with the letter or sign to use instead, or
/// `None` for one to leave as typed (so that a shorter sequence inside it is not fixed alone).
pub(crate) type Sequences = &'static [(&'static str, Option<char>)];

/// A language's [`Sequences`] and its message for a word that has one, for
/// [`crate::script_checks::check`].
pub(crate) struct InParts {
    /// The sequences.
    pub(crate) sequences: Sequences,
    /// The message of a word typed with one.
    pub(crate) message: &'static str,
}

/// The Gujarati vowel letters (and the one vowel sign) Unicode lists as not to be composed from
/// parts (Core Specification, section 12.4, "Gujarati Vowel Letters"). `અ` `ા` `ૅ` is left as
/// typed: that table gives it as `ઓ`, though its shape and the `ૉ` row are those of `ઑ`. `અ` `ા`
/// `ે` is `ઓ`, as the sign `ો` is drawn (`ા` with `ે`'s stroke) and as `અ` `ા` `ૈ` is `ઔ`; `અ` `ૅ`
/// `ા` is `ઑ`, from the table's `ૉ` and `ઑ` rows.
pub(crate) const GUJARATI: Sequences = &[
    ("\u{0A85}\u{0ABE}", Some('\u{0A86}')),
    ("\u{0A85}\u{0AC5}", Some('\u{0A8D}')),
    ("\u{0A85}\u{0AC7}", Some('\u{0A8F}')),
    ("\u{0A85}\u{0AC8}", Some('\u{0A90}')),
    ("\u{0A85}\u{0AC9}", Some('\u{0A91}')),
    ("\u{0A85}\u{0ACB}", Some('\u{0A93}')),
    ("\u{0A85}\u{0ACC}", Some('\u{0A94}')),
    ("\u{0A85}\u{0ABE}\u{0AC8}", Some('\u{0A94}')),
    ("\u{0A85}\u{0ABE}\u{0AC7}", Some('\u{0A93}')),
    ("\u{0A85}\u{0AC5}\u{0ABE}", Some('\u{0A91}')),
    ("\u{0A85}\u{0ABE}\u{0AC5}", None),
    ("\u{0AC5}\u{0ABE}", Some('\u{0AC9}')),
];

/// The Devanagari vowel letters Unicode lists as not to be composed from parts (Core
/// Specification, section 12.1, Table 12-1 "Devanagari Vowel Letters", the same in versions 16.0
/// to 18.0): every row of the table, then the five that apply it twice, `अ` `ा` and a sign whose
/// row starts from `आ` (`अ` `ा` `ॅ` is `आ` `ॅ`, which is `ऑ`), so none is half fixed.
pub(crate) const DEVANAGARI: Sequences = &[
    ("\u{0905}\u{0946}", Some('\u{0904}')),
    ("\u{0905}\u{093E}", Some('\u{0906}')),
    ("\u{0930}\u{094D}\u{0907}", Some('\u{0908}')),
    ("\u{0909}\u{0941}", Some('\u{090A}')),
    ("\u{090F}\u{0945}", Some('\u{090D}')),
    ("\u{090F}\u{0946}", Some('\u{090E}')),
    ("\u{090F}\u{0947}", Some('\u{0910}')),
    ("\u{0905}\u{0949}", Some('\u{0911}')),
    ("\u{0906}\u{0945}", Some('\u{0911}')),
    ("\u{0905}\u{094A}", Some('\u{0912}')),
    ("\u{0906}\u{0946}", Some('\u{0912}')),
    ("\u{0905}\u{094B}", Some('\u{0913}')),
    ("\u{0906}\u{0947}", Some('\u{0913}')),
    ("\u{0905}\u{094C}", Some('\u{0914}')),
    ("\u{0906}\u{0948}", Some('\u{0914}')),
    ("\u{0905}\u{0945}", Some('\u{0972}')),
    ("\u{0905}\u{093A}", Some('\u{0973}')),
    ("\u{0905}\u{093B}", Some('\u{0974}')),
    ("\u{0906}\u{093A}", Some('\u{0974}')),
    ("\u{0905}\u{094F}", Some('\u{0975}')),
    ("\u{0905}\u{0956}", Some('\u{0976}')),
    ("\u{0905}\u{0957}", Some('\u{0977}')),
    ("\u{0905}\u{093E}\u{0945}", Some('\u{0911}')),
    ("\u{0905}\u{093E}\u{0946}", Some('\u{0912}')),
    ("\u{0905}\u{093E}\u{0947}", Some('\u{0913}')),
    ("\u{0905}\u{093E}\u{0948}", Some('\u{0914}')),
    ("\u{0905}\u{093E}\u{093A}", Some('\u{0974}')),
];

/// `w` with every sequence of `table` replaced by its letter (or kept as typed), the longest
/// first where two start at one place (`અ` `ા` `ૈ` is `ઔ`, not `આ` and `ૈ`), or `None` when
/// nothing changed.
pub(crate) fn compose(w: &str, table: Sequences) -> Option<String> {
    let mut out = String::with_capacity(w.len());
    let mut changed = false;
    let mut rest = w;
    while let Some(c) = rest.chars().next() {
        let found = table.iter().filter(|(s, _)| !s.is_empty() && rest.starts_with(s)).max_by_key(|(s, _)| s.len());
        let len = match found {
            Some(&(s, Some(letter))) => {
                out.push(letter);
                changed = true;
                s.len()
            }
            Some(&(s, None)) => {
                out.push_str(s);
                s.len()
            }
            None => {
                out.push(c);
                c.len_utf8()
            }
        };
        rest = rest.get(len..).unwrap_or_default();
    }
    changed.then_some(out)
}

/// `fixed`, a word typed in parts (`typed`, trimmed) as it should be typed, as a suggestion: as
/// `d` shows its words (`OCONV`), when it is one word the ranking takes (no space, not too long)
/// and `d` lists it and may suggest it, spelled as it is or as `variant` spells it. Never `typed`
/// itself, which `OCONV` could give back.
pub(crate) fn fixed_suggestion(d: &crate::affix::AffixDict, typed: &str, fixed: &str, variant: Option<fn(&str) -> Option<String>>) -> Option<String> {
    let fixed = fixed.trim();
    let one_word = !fixed.is_empty() && fixed.chars().count() <= crate::affix_suggest::MAX_LETTERS && !fixed.contains(char::is_whitespace);
    if !one_word {
        return None;
    }
    // As spelled, never through a case variant of a stem kept from suggestions.
    let listed = |w: &str| d.check(w) && d.can_suggest_cased(w, w);
    let spelled = if listed(fixed) { fixed.to_owned() } else { variant.and_then(|v| v(fixed)).filter(|v| listed(v))? };
    let shown = d.output(&spelled).into_owned();
    (shown != typed).then_some(shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gujarati_vowels_typed_in_parts_become_their_letters() {
        for (typed, want) in [
            ("અાકાશ", "આકાશ"),
            ("અેક", "એક"),
            ("અોરડો", "ઓરડો"),
            ("અૌષધ", "ઔષધ"),
            ("અૈરાવત", "ઐરાવત"),
            ("અૉફિસ", "ઑફિસ"),
            // Three parts, and the sign ૉ typed as ૅ and ા after a consonant.
            ("અાૈષધ", "ઔષધ"),
            ("અાેરડો", "ઓરડો"),
            ("અૅાફિસ", "ઑફિસ"),
            ("અૅક", "ઍક"),
            ("ડૅાક્ટર", "ડૉક્ટર"),
            // Twice in one word.
            ("અાઅેક", "આએક"),
        ] {
            assert_eq!(compose(typed, GUJARATI).as_deref(), Some(want), "{typed:?}");
        }
        // Words typed right, a lone અ and a sign on another letter are left alone.
        // So is અ ા ૅ, which Unicode's table and the letters' shapes read differently, rather than half fixed to આ ૅ.
        for w in ["આકાશ", "અમદાવાદ", "અ", "ઘરે", "કા", "", "અાૅફિસ"] {
            assert_eq!(compose(w, GUJARATI), None, "{w:?}");
        }
    }

    #[test]
    fn devanagari_vowels_typed_in_parts_become_their_letters() {
        for (typed, want) in [
            ("अाज", "आज"),
            ("अोर", "ओर"),
            ("अौरत", "औरत"),
            ("एेसा", "ऐसा"),
            ("उुपर", "ऊपर"),
            ("अॉफ़िस", "ऑफ़िस"),
            ("अॅ", "ॲ"),
            ("एॅ", "ऍ"),
            // A row from आ, and the same vowel typed as अ, ा and the sign.
            ("आेर", "ओर"),
            ("अाेर", "ओर"),
            ("अाैरत", "औरत"),
            ("अाॅफ़िस", "ऑफ़िस"),
            // ई typed as र, virama and इ, after a consonant as text converted from old fonts has it.
            ("कर्इ", "कई"),
            // Twice in one word.
            ("अाजअोर", "आजओर"),
        ] {
            assert_eq!(compose(typed, DEVANAGARI).as_deref(), Some(want), "{typed:?}");
        }
        // Words typed right, a lone अ, signs on consonants and a र with virama before a consonant.
        for w in ["आज", "अमर", "अ", "कोई", "घरों", "धर्म", "", "ज़मीन"] {
            assert_eq!(compose(w, DEVANAGARI), None, "{w:?}");
        }
    }

    proptest::proptest! {
        /// Composing finds every sequence: the result has none left, and composing it again does nothing.
        #[test]
        fn composing_leaves_no_sequence(s in "[\u{0A85}\u{0A86}\u{0A95}\u{0ABE}\u{0AC5}\u{0AC7}\u{0AC8}\u{0ACB} a]{0,24}") {
            if let Some(fixed) = compose(&s, GUJARATI) {
                proptest::prop_assert!(fixed != s && fixed.len() < s.len());
                proptest::prop_assert_eq!(compose(&fixed, GUJARATI), None, "{:?} -> {:?}", s, fixed);
            }
        }

        /// The same for Devanagari, whose table has rows from `आ` and `ए` too.
        #[test]
        fn composing_devanagari_leaves_no_sequence(s in "[\u{0905}\u{0906}\u{0907}\u{090F}\u{0915}\u{0930}\u{093A}\u{093E}\u{0945}\u{0946}\u{0947}\u{0948}\u{094B}\u{094D} a]{0,24}") {
            if let Some(fixed) = compose(&s, DEVANAGARI) {
                proptest::prop_assert!(fixed != s && fixed.len() < s.len());
                proptest::prop_assert_eq!(compose(&fixed, DEVANAGARI), None, "{:?} -> {:?}", s, fixed);
            }
        }
    }
}
