//! Gujarati suggestions: the shared ranking ([`crate::affix_suggest`]) with the installed
//! dictionary's own MAP/REP/TRY/KEY tables and nothing Gujarati hard-coded.

use crate::affix::AffixDict;
use crate::affix_suggest::Tuning;

/// Spelling suggestions for a Gujarati word, best first, at most `max`.
pub fn suggest(word: &str, max: usize) -> Vec<String> {
    suggest_in(&super::dictionary(), word, max)
}

/// [`suggest`] against a given dictionary. A word with a vowel letter typed in parts (`અ` + `ા`
/// for `આ`) is ranked as it should be typed, since the dictionary spells its words so, and that
/// spelling comes first (as the dictionary shows its words) when the dictionary has it and the
/// word is one the ranking takes (one word, not too long).
pub fn suggest_in(d: &AffixDict, word: &str, max: usize) -> Vec<String> {
    let Some(fixed) = crate::vowel_letters::compose(word, crate::vowel_letters::GUJARATI) else {
        return crate::affix_suggest::suggest_in(d, word, max, &Tuning::DEFAULT);
    };
    // The ranking leaves out the fixed spelling, not the word as typed, which OCONV can give back:
    // ask for one more and drop the typed word before the limit, so it takes no slot.
    let input = word.trim();
    let mut out = crate::affix_suggest::suggest_in(d, &fixed, max.saturating_add(1), &Tuning::DEFAULT);
    out.retain(|s| s != input);
    let fixed = fixed.trim();
    let one_word = !fixed.is_empty() && fixed.chars().count() <= crate::affix_suggest::MAX_LETTERS && !fixed.contains(char::is_whitespace);
    if max > 0 && one_word && d.check(fixed) && d.can_suggest(fixed) {
        let shown = d.output(fixed).into_owned();
        if shown != input {
            out.retain(|s| *s != shown);
            out.insert(0, shown);
        }
    }
    out.truncate(max);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestion_results_stay_bounded_on_complex_inputs() {
        crate::gu::test_dict::install();
        for word in ["zqખૂબલાંબોશબ્દગુજરાતી", "પુસતક", "પરીક્ષણણ"] {
            let res = suggest(word, 6);
            assert!(res.len() <= 6, "{word}: got {} suggestions", res.len());
            assert!(!res.contains(&"zqપ્રતિબંધિત".to_string()));
            for s in &res {
                assert!(!s.is_empty());
                assert!(super::super::is_correct(s), "suggested word {s} should be valid");
            }
        }
    }

    /// A NOSUGGEST stem stays correct spelling, but the Gujarati collector never offers it or any
    /// prefixed, suffixed, REP-reached or recased form of it; ordinary stems are still offered.
    #[test]
    fn nosuggest_stems_and_forms_are_never_offered() {
        let aff = "SET UTF-8\nNOSUGGEST N\nFORBIDDENWORD F\nTRY abeklmnostxy\nMAP 1\nMAP ae\nKEY ak\nREP 2\nREP xy toka\nREP zz normal\nPFX X Y 1\nPFX X 0 pre .\nSFX A Y 1\nSFX A 0 ble/B .\nSFX B Y 1\nSFX B 0 s .\n";
        let d = AffixDict::from_hunspell(aff, "4\ntoka/NXA\nnormal/XA\nTkname/N\nbanned/F\n", &[]).unwrap();
        for word in d.forms("toka").into_iter().chain(["TOKA".into(), "Toka".into(), "Tkname".into(), "TKNAME".into()]) {
            assert!(d.check(&word), "NOSUGGEST is still correct: {word}");
            assert!(!d.can_suggest(&word), "NOSUGGEST form: {word}");
        }
        for input in ["tokax", "tokablesx", "pretokax", "pretokablesx", "toka", "TOKA", "tkname", "teka", "xy", "normaltoka", "toak", "taak"] {
            let got = suggest_in(&d, input, 32);
            assert!(got.iter().all(|w| w.split(' ').all(|part| d.can_suggest(part))), "{input}: {got:?}");
            assert!(got.iter().all(|w| !w.to_lowercase().contains("toka") && w.to_lowercase() != "tkname"), "{input}: {got:?}");
        }
        assert!(suggest_in(&d, "norrmal", 8).contains(&"normal".into()));
        assert!(suggest_in(&d, "zz", 8).contains(&"normal".into()));
        // Filtering happens before display casing: an ordinary mixed-case stem keeps its all-caps
        // suggestion, with and without a NOSUGGEST declaration.
        for aff in ["", "NOSUGGEST N\n"] {
            let ordinary = AffixDict::from_hunspell(aff, "2\nmixCase\nhidden/N\n", &[]).unwrap();
            assert!(suggest_in(&ordinary, "MIXCASX", 8).contains(&"MIXCASE".into()));
        }

        // The same contract in Gujarati script, with Gujarati affixes and REP pairs.
        let aff = "SET UTF-8\nNOSUGGEST N\nTRY ગુપ્તસામાન્યઅોં\nREP 2\nREP ગુપત ગુપ્ત\nREP સામાનય સામાન્ય\nPFX X Y 1\nPFX X 0 અ .\nSFX A Y 1\nSFX A 0 ો/B .\nSFX B Y 1\nSFX B 0 માં .\n";
        let d = AffixDict::from_hunspell(aff, "2\nગુપ્ત/NXA\nસામાન્ય/XA\n", &[]).unwrap();
        let hidden = d.forms("ગુપ્ત");
        assert!(hidden.contains(&"અગુપ્તો".into()) && hidden.contains(&"ગુપ્તોમાં".into()), "{hidden:?}");
        for word in hidden.iter().chain(&["અગુપ્તોમાં".to_string()]) {
            assert!(d.check(word), "NOSUGGEST is still correct: {word}");
            assert!(!d.can_suggest(word), "NOSUGGEST form: {word}");
        }
        for input in ["ગુપત", "અગુપત", "ગુપતો", "અગુપતોમાં", "ગુપ્તત", "અગુપ્તોમા"]
        {
            let got = suggest_in(&d, input, 32);
            assert!(got.iter().all(|w| w.split(' ').all(|part| d.can_suggest(part))), "{input}: {got:?}");
            assert!(got.iter().all(|w| !w.contains("ગુપ્ત")), "{input}: {got:?}");
        }
        assert!(suggest_in(&d, "સામાનય", 8).contains(&"સામાન્ય".into()));
        assert!(suggest_in(&d, "અસામાનયો", 8).contains(&"અસામાન્યો".into()));
    }

    #[test]
    fn gujarati_suggestions_use_runtime_tables() {
        crate::gu::test_dict::install();
        for (word, want) in [("શાલા", "શાળા"), ("પાની", "પાણી"), ("પ્રેમમ", "પ્રેમ"), ("પરીકશણ", "પરીક્ષણ")]
        {
            let s = suggest(word, 8);
            assert!(s.contains(&want.into()), "{word}: {s:?}");
        }
    }

    /// A word with a vowel letter typed in parts (`ઓ` as `અ` + `ો`) and another slip is ranked
    /// as it should be typed, so the dictionary's word is found.
    #[test]
    fn vowel_letters_typed_in_parts_are_ranked_as_typed_right() {
        crate::gu::test_dict::install();
        let s = suggest("ગામઅોમા", 8);
        assert!(s.contains(&"ગામઓમાં".into()), "{s:?}");
        // With no other slip, the word typed right is the first suggestion.
        assert_eq!(suggest("ઘરઅો", 8).first().map(String::as_str), Some("ઘરઓ"));
        assert!(suggest("ઘરઅો", 0).is_empty());
        // That word is shown as the dictionary shows its words (OCONV), and only for one word.
        let d = AffixDict::from_hunspell("SET UTF-8\nOCONV 1\nOCONV ઓ X\n", "1\nઘરઓ\n", &[]).unwrap();
        let first = suggest_in(&d, "ઘરઅો", 8).into_iter().next();
        assert_eq!(first.as_deref(), Some(&*d.output("ઘરઓ")));
        assert_ne!(first.as_deref(), Some("ઘરઓ"));
        // Never the input itself, even when the dictionary shows the word typed in parts.
        let d = AffixDict::from_hunspell("SET UTF-8\nOCONV 1\nOCONV ઓ અો\n", "1\nઘરઓ\n", &[]).unwrap();
        assert!(!suggest_in(&d, "ઘરઅો", 1).contains(&"ઘરઅો".into()));
        // Then it takes no slot: another word is still offered when one is asked for.
        let d = AffixDict::from_hunspell("SET UTF-8\nREP 1\nREP ઘરઓ ઘરઔ\nOCONV 1\nOCONV ઓ અો\n", "2\nઘરઓ\nઘરઔ\n", &[]).unwrap();
        assert_eq!(suggest_in(&d, "ઘરઅો", 1), ["ઘરઔ"]);
        let d = AffixDict::from_hunspell("SET UTF-8\nREP 1\nREP ઘરઓ ઘરઔ\nOCONV 1\nOCONV ઔ અો\n", "1\nઘરઔ\n", &[]).unwrap();
        assert!(!suggest_in(&d, "ઘરઅો", 8).contains(&"ઘરઅો".into()));
        // A ranked word shown as the typed one takes no slot either: two asked for, two given.
        let d = AffixDict::from_hunspell("SET UTF-8\nREP 2\nREP ઘરઓ ઘરઔ\nREP ઘરઓ ઘરએ\nOCONV 1\nOCONV ઔ અો\n", "3\nઘરઓ\nઘરઔ\nઘરએ\n", &[]).unwrap();
        let s = suggest_in(&d, "ઘરઅો", 2);
        assert_eq!(s.len(), 2, "{s:?}");
        assert_eq!(s.first().map(String::as_str), Some("ઘરઓ"), "{s:?}");
        assert!(!s.contains(&"ઘરઅો".into()), "{s:?}");
        let d = AffixDict::from_hunspell("SET UTF-8\n", "1\nઘરઓ ગામ\n", &[]).unwrap();
        assert!(d.check("ઘરઓ ગામ"));
        assert!(suggest_in(&d, "ઘરઅો ગામ", 8).is_empty());
    }

    #[test]
    fn suggestions_stay_bounded_and_skip_forbidden_words() {
        crate::gu::test_dict::install();
        for w in ["", "બે શબ્દો", &"શ".repeat(41)] {
            assert!(suggest(w, 4).is_empty());
        }
        assert!(suggest("ઘર", 0).is_empty());
        assert!(suggest_in(&AffixDict::default(), "ઘર", 4).is_empty());
        assert!(suggest("ઘર", 4).len() <= 4);
        assert!(!suggest("ઘર", 4).contains(&"ઘર".into()));
        assert!(!suggest("zqપ્રતિબંધિત", 8).contains(&"zqપ્રતિબંધિત".into()));
    }
}
