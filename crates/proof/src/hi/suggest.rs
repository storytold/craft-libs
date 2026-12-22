//! Hindi suggestions: the shared ranking ([`crate::affix_suggest`]) with the installed
//! dictionary's own MAP/REP/TRY/KEY tables. The Hindi rules are that a vowel letter typed in
//! parts is fixed first and that a loanword's nukta may be left out ([`suggest_in`]).

use crate::affix::AffixDict;
use crate::affix_suggest::Tuning;

/// Spelling suggestions for a Hindi word, best first, at most `max`.
pub fn suggest(word: &str, max: usize) -> Vec<String> {
    suggest_in(&super::dictionary(), word, max)
}

/// [`suggest`] against a given dictionary. A word with a vowel letter typed in parts (`अ` + `ा`
/// for `आ`) is corrected as it should be typed ([`crate::vowel_letters`]), since the dictionary
/// spells its words so; that spelling comes first (as the dictionary shows its words, with its
/// nukta letters spelled as the dictionary lists them) when the dictionary has it and the word is
/// one the ranking takes (one word, not too long). A word with a nukta on `क ख ग ज फ` is then
/// corrected as written without it ([`crate::devanagari::without_loan_nukta`]), for a dictionary
/// that lists the loanword so, then as typed, for one that lists it with the nukta. The word as
/// typed is never offered, nor is a spelling the dictionary forbids in the other form of its nukta
/// letters ([`crate::script_checks::forbids_other_form`]).
pub fn suggest_in(d: &AffixDict, word: &str, max: usize) -> Vec<String> {
    // The shared search trims its input, so the typed word is left out as trimmed.
    let word = word.trim();
    let fixed = crate::vowel_letters::compose(word, crate::vowel_letters::DEVANAGARI);
    // The spelling corrected from here on.
    let target = fixed.as_deref().unwrap_or(word);
    // The shared search takes only one word of bounded length; so does the plain spelling.
    let one_word = !target.contains(char::is_whitespace) && target.chars().count() <= crate::affix_suggest::MAX_LETTERS;
    let plain = crate::devanagari::without_loan_nukta(target).filter(|_| one_word);
    let right = |s: &String| !crate::script_checks::forbids_other_form(&crate::devanagari::SCRIPT, d, s);
    if fixed.is_none() && plain.is_none() {
        return crate::affix_suggest::suggest_in(d, word, max, &Tuning::DEFAULT).into_iter().filter(right).collect();
    }
    if max == 0 {
        return Vec::new();
    }
    let variant = crate::devanagari::nukta_variant as fn(&str) -> Option<String>;
    let mut out: Vec<String> =
        fixed.as_deref().and_then(|f| crate::vowel_letters::fixed_suggestion(d, word, f, Some(variant))).filter(right).into_iter().collect();
    // The shared search leaves out its own input, not the word as typed, which OCONV or REP can
    // give back, so each search asks for one more.
    let add = |out: &mut Vec<String>, s: String| {
        if out.len() < max && s != word && !out.contains(&s) && right(&s) {
            out.push(s);
        }
    };
    if let Some(plain) = plain {
        // The plain spelling itself comes first when the dictionary offers it, as the dictionary
        // reads it and then as shown (`OCONV`, as the shared search's results are).
        if d.can_suggest_cased(&plain, &plain) {
            add(&mut out, d.output(&d.normalize(&plain)).into_owned());
        }
        for s in crate::affix_suggest::suggest_in(d, &plain, max.saturating_add(1), &Tuning::DEFAULT) {
            add(&mut out, s);
        }
        if out.len() >= max {
            return out;
        }
    }
    for s in crate::affix_suggest::suggest_in(d, target, max.saturating_add(1), &Tuning::DEFAULT) {
        add(&mut out, s);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hindi_suggestions_use_runtime_tables() {
        crate::hi::test_dict::install();
        // MAP (ि/ी, ं/ँ), REP (कश → क्ष) and a doubled letter.
        for (word, want) in [("पानि", "पानी"), ("गांव", "गाँव"), ("परीकशण", "परीक्षण"), ("प्रेमम", "प्रेम"), ("किताबो", "किताबों")]
        {
            let s = suggest(word, 8);
            assert!(s.contains(&want.into()), "{word}: {s:?}");
        }
    }

    #[test]
    fn suggestions_stay_bounded_and_skip_forbidden_words() {
        crate::hi::test_dict::install();
        for w in ["", "दो शब्द", &"क".repeat(41)] {
            assert!(suggest(w, 4).is_empty());
        }
        assert!(suggest("घर", 0).is_empty());
        assert!(suggest_in(&AffixDict::default(), "घर", 4).is_empty());
        for word in ["zqबहुतलंबाहिंदीशब्द", "किताबब", "परीक्षणण"] {
            let res = suggest(word, 6);
            assert!(res.len() <= 6, "{word}: got {} suggestions", res.len());
            assert!(!res.contains(&"zqप्रतिबंधित".to_string()), "{word}: {res:?}");
            assert!(res.iter().all(|s| !s.is_empty() && crate::hi::is_correct(s)), "{word}: {res:?}");
        }
    }

    /// A misspelled loanword with a nukta gets the dictionary's spelling without it first, and
    /// one the dictionary lists with the nukta still gets that; the word as typed is never offered.
    #[test]
    fn loanword_nukta_misspellings_get_the_listed_spelling() {
        let d = AffixDict::from_hunspell("SET UTF-8\n", "3\nइज्जतदार\nजरा\nमज\u{093C}ा\n", &[]).unwrap();
        // Two nuktas and a slip are too far apart for the shared search alone.
        assert_eq!(suggest_in(&d, "इज\u{093C}्ज\u{093C}तदारर", 8).first().map(String::as_str), Some("इज्जतदार"));
        assert_eq!(suggest_in(&d, " ज\u{093C}रा ", 1), ["जरा"]);
        assert!(suggest_in(&d, "मज\u{093C}ाा", 8).contains(&"मज\u{093C}ा".into()));
        assert!(suggest_in(&d, "ज\u{093C}राा", 0).is_empty());
        // Only for one word, as the shared search.
        let d = AffixDict::from_hunspell("SET UTF-8\n", "1\nजरा मजा\n", &[]).unwrap();
        assert!(suggest_in(&d, "ज\u{093C}रा मजा", 8).is_empty());
        let d = AffixDict::from_hunspell("SET UTF-8\nREP 1\nREP ज ज\u{093C}\n", "2\nजरा\nज\u{093C}रा\n", &[]).unwrap();
        for max in [1, 8] {
            let s = suggest_in(&d, "ज\u{093C}रा", max);
            assert!(s.len() <= max && !s.contains(&"ज\u{093C}रा".into()), "{max}: {s:?}");
        }
        // Not a listed spelling that is wrong because its other form is forbidden, also as the
        // fixed form of a word typed in parts.
        let d = AffixDict::from_hunspell("SET UTF-8\nFORBIDDENWORD F\n", "4\n\u{095B}रा\nज\u{093C}रा/F\nआ\u{095B}ाद\nआज\u{093C}ाद/F\n", &[]).unwrap();
        assert!(!suggest_in(&d, "\u{095B}राा", 8).contains(&"\u{095B}रा".into()));
        assert!(!suggest_in(&d, "रा", 8).contains(&"\u{095B}रा".into()));
        assert!(!suggest_in(&d, "अा\u{095B}ाद", 8).contains(&"आ\u{095B}ाद".into()));
        // Shown as the dictionary reads it (ICONV), then as it shows its words (OCONV).
        let d = AffixDict::from_hunspell("SET UTF-8\nICONV 1\nICONV x र\nOCONV 1\nOCONV x क\n", "1\nजरा\n", &[]).unwrap();
        assert_eq!(suggest_in(&d, "ज\u{093C}xा", 1), ["जरा"]);
        // A vowel letter typed in parts is fixed before the nukta is taken off: अाज़ाद is आजाद.
        let d = AffixDict::from_hunspell("SET UTF-8\n", "1\nआजाद\n", &[]).unwrap();
        assert_eq!(suggest_in(&d, "अाज\u{093C}ाद", 1), ["आजाद"]);
    }

    #[test]
    fn vowel_letters_typed_in_parts_are_ranked_as_typed_right() {
        // A second slip is still corrected; with none, the word typed right comes first.
        let d = AffixDict::from_hunspell("SET UTF-8\n", "2\nआज\nआजकल\n", &[]).unwrap();
        assert!(suggest_in(&d, "अाजकलल", 8).contains(&"आजकल".into()));
        assert_eq!(suggest_in(&d, "अाज", 8).first().map(String::as_str), Some("आज"));
        assert!(suggest_in(&d, "अाज", 0).is_empty());
        // A dictionary that lists the nukta letter precomposed gets its own spelling first.
        let d = AffixDict::from_hunspell("SET UTF-8\n", "1\nआ\u{095B}ाद\n", &[]).unwrap();
        assert_eq!(suggest_in(&d, "अाज\u{093C}ाद", 8).first().map(String::as_str), Some("आ\u{095B}ाद"));
        // Shown as the dictionary shows its words (OCONV); never the input, and then it takes no
        // slot: two asked for, two given.
        let d = AffixDict::from_hunspell("SET UTF-8\nOCONV 1\nOCONV आ X\n", "1\nआज\n", &[]).unwrap();
        assert_eq!(suggest_in(&d, "अाज", 8).first().map(String::as_str), Some("Xज"));
        let d = AffixDict::from_hunspell("SET UTF-8\nREP 2\nREP आज औज\nREP आज एज\nOCONV 1\nOCONV औ अा\n", "3\nआज\nऔज\nएज\n", &[]).unwrap();
        let s = suggest_in(&d, "अाज", 2);
        assert_eq!(s, ["आज", "एज"]);
        // Not a word kept from suggestions (NOSUGGEST), through another case of it either.
        let d = AffixDict::from_hunspell("SET UTF-8\nNOSUGGEST N\n", "2\nxआ\nXआ/N\n", &[]).unwrap();
        assert!(!suggest_in(&d, "Xअा", 8).contains(&"Xआ".into()));
        // Only for one word.
        let d = AffixDict::from_hunspell("SET UTF-8\n", "1\nआज घर\n", &[]).unwrap();
        assert!(suggest_in(&d, "अाज घर", 8).is_empty());
    }

    /// A NOSUGGEST stem stays correct spelling, but the Hindi collector never offers it or any
    /// prefixed, suffixed or REP-reached form of it; ordinary stems are still offered.
    #[test]
    fn nosuggest_stems_and_forms_are_never_offered() {
        let aff = "SET UTF-8\nNOSUGGEST N\nTRY गुप्तसामान्यअताएँ\nREP 2\nREP गुपत गुप्त\nREP सामानय सामान्य\nPFX X Y 1\nPFX X 0 अ .\nSFX A Y 1\nSFX A 0 ता/B .\nSFX B Y 1\nSFX B 0 एँ .\n";
        let d = AffixDict::from_hunspell(aff, "2\nगुप्त/NXA\nसामान्य/XA\n", &[]).unwrap();
        let hidden = d.forms("गुप्त");
        assert!(hidden.contains(&"अगुप्त".into()) && hidden.contains(&"गुप्तताएँ".into()), "{hidden:?}");
        for word in hidden.iter().chain(&["अगुप्तताएँ".to_string()]) {
            assert!(d.check(word), "NOSUGGEST is still correct: {word}");
            assert!(!d.can_suggest(word), "NOSUGGEST form: {word}");
        }
        for input in ["गुपत", "अगुपत", "गुपतता", "अगुपतताएँ", "गुप्तत", "अगुप्तताए"]
        {
            let got = suggest_in(&d, input, 32);
            assert!(got.iter().all(|w| w.split(' ').all(|part| d.can_suggest(part))), "{input}: {got:?}");
            assert!(got.iter().all(|w| !w.contains("गुप्त")), "{input}: {got:?}");
        }
        assert!(suggest_in(&d, "सामानय", 8).contains(&"सामान्य".into()));
        assert!(suggest_in(&d, "असामानयता", 8).contains(&"असामान्यता".into()));
    }
}
