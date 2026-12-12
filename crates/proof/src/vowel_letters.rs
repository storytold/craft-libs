//! Vowel letters typed in parts: an independent vowel written as `અ` and a vowel sign (`અ` +
//! `ા`) instead of its own letter (`આ`). Many fonts draw both alike and text converted from older
//! fonts is full of them, but Unicode says not to use them (the Core Specification's tables of
//! vowel letters, chapter 12), and no dictionary lists a word spelled so. A script gives its
//! table; Gujarati's is here, and Devanagari's (`अ` + `ा` and the rest) can be added the same way.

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

    proptest::proptest! {
        /// Composing finds every sequence: the result has none left, and composing it again does nothing.
        #[test]
        fn composing_leaves_no_sequence(s in "[\u{0A85}\u{0A86}\u{0A95}\u{0ABE}\u{0AC5}\u{0AC7}\u{0AC8}\u{0ACB} a]{0,24}") {
            if let Some(fixed) = compose(&s, GUJARATI) {
                proptest::prop_assert!(fixed != s && fixed.len() < s.len());
                proptest::prop_assert_eq!(compose(&fixed, GUJARATI), None, "{:?} -> {:?}", s, fixed);
            }
        }
    }
}
