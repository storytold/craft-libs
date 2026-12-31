//! Hindi proofing using the installed Hunspell `hi_IN` dictionary (never bundled).
//! Suggestions use its runtime MAP/REP/TRY/KEY tables. Spelling and the generic checks are the
//! ones Gujarati shares, with Devanagari's letters and digits and Hindi messages. Hyphenation is
//! by akshara ([`crate::indic`]).

pub mod grammar;
pub(crate) mod suggest;
#[cfg(test)]
pub(crate) mod test_dict;

use std::sync::Arc;

use crate::affix::AffixDict;
use crate::slot::DictSlot;

pub use suggest::suggest;

/// File names of a Hindi Hunspell dictionary.
const NAMES: &[&str] = &["hi_IN", "hi-IN", "hi"];

/// The Hindi dictionary, found on first use (see [`DictSlot`]).
pub(crate) static DICT: DictSlot<AffixDict> = DictSlot::new(NAMES, "Hindi");

/// The Hindi dictionary: the installed Hunspell `hi_IN` (read on first use), one given with
/// [`install_dictionary`], or an empty one when none is available (Hindi spelling is off then;
/// see [`has_dictionary`]).
pub fn dictionary() -> Arc<AffixDict> {
    DICT.get()
}

/// Use this Hindi dictionary from now on (Hunspell `.aff` and `.dic` text, decoded to UTF-8),
/// for example one the user picked. On error the current dictionary stays.
pub fn install_dictionary(aff: &str, dic: &str) -> Result<(), String> {
    DICT.install(aff, dic)
}

/// Is a Hindi dictionary available (spelling is checked)?
pub fn has_dictionary() -> bool {
    DICT.has_dictionary()
}

/// Is `word` spelled correctly in Hindi? Numbers (ASCII or Devanagari digits), single letters,
/// short words with digits and words in other scripts are accepted, and so is every word when no
/// Hindi dictionary is installed. A nukta letter matches the dictionary however either spells it
/// (`ज़`, U+095B, or `ज` and the nukta), and a loanword's nukta on `क ख ग ज फ` may be written or
/// left out (`ज़मीन`, `जमीन`), whichever way the dictionary lists the word. A word with a vowel
/// letter typed in parts (`अ` + `ा` for `आ`) is also looked up as it should be typed.
pub fn is_correct(word: &str) -> bool {
    is_correct_with(&dictionary(), word)
}

/// [`is_correct`] with the File › Options › Proofing choices: with Ignore words that contain
/// numbers off, words with digits are checked.
pub fn is_correct_with_options(word: &str, opts: &crate::Options) -> bool {
    check(&dictionary(), word, opts)
}

/// [`is_correct`] against a given dictionary (an empty one accepts everything).
pub fn is_correct_with(d: &AffixDict, word: &str) -> bool {
    check(d, word, &crate::Options::default())
}

/// Is `word` accepted only as it should be typed: it has a vowel letter typed in parts, and the
/// dictionary (and the user dictionary) does not accept it as typed? The grammar checks report
/// such a word; spelling marks it when they do not run.
pub(crate) fn typed_in_parts(word: &str, opts: &crate::Options) -> bool {
    let d = dictionary();
    !d.is_empty()
        && crate::vowel_letters::compose(word, crate::vowel_letters::DEVANAGARI).is_some()
        && !crate::script_checks::is_correct(&crate::devanagari::SCRIPT, &d, word, opts)
}

/// [`is_correct_with_options`] against a given dictionary. A word with a vowel letter typed in
/// parts is also looked up as it should be typed ([`crate::script_checks::is_correct_in_parts`]),
/// with its nukta letters spelled either way.
fn check(d: &AffixDict, word: &str, opts: &crate::Options) -> bool {
    crate::script_checks::is_correct_in_parts(&crate::devanagari::SCRIPT, crate::vowel_letters::DEVANAGARI, d, word, opts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forbidden_nukta_encoding_overrides_the_other_listed_encoding() {
        let composed = "\u{095B}रा";
        let decomposed = "ज\u{093C}रा";
        for (listed, forbidden) in [(composed, decomposed), (decomposed, composed)] {
            let dic = format!("4\n{listed}\n{forbidden}/F\nजरा\nघर\n");
            let d = AffixDict::from_hunspell("SET UTF-8\nFORBIDDENWORD F\n", &dic, &[]).unwrap();
            assert!(!is_correct_with(&d, listed), "{listed:?}");
            assert!(!is_correct_with(&d, forbidden), "{forbidden:?}");
            assert!(!is_correct_with(&d, &format!("घर-{listed}")), "{listed:?}");
            assert!(is_correct_with(&d, "जरा"));
        }
    }

    #[test]
    fn dictionary_lookup_accepts_hindi_file_names() {
        let dir = std::env::temp_dir().join(format!("wordcraft-hi-aliases-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["hi_IN", "hi-IN", "hi"] {
            std::fs::write(dir.join(format!("{name}.aff")), test_dict::AFF).unwrap();
            std::fs::write(dir.join(format!("{name}.dic")), test_dict::DIC).unwrap();
            let (aff, dic) = crate::hunspell::find_in(&dir, NAMES).unwrap();
            let d = crate::hunspell::load(&aff, &dic).unwrap();
            assert!(is_correct_with(&d, "किताबें"));
            std::fs::remove_file(aff).unwrap();
            std::fs::remove_file(dic).unwrap();
        }
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn hindi_words_affixes_and_misspellings() {
        test_dict::install();
        assert!(has_dictionary());
        for w in [
            "घर",
            "घरों",
            "किताब",
            "किताबें",
            "किताबों",
            "कमरा",
            "कमरे",
            "कमरों",
            "बच्चे",
            "बच्चों",
            "गाँव",
            "गाँवों",
            "सफल",
            "असफल",
            "परीक्षण",
            "घर-शहर",
            "“किताब”",
        ] {
            assert!(is_correct(w), "{w}");
        }
        for w in ["घरर", "किताबब", "पानीई", "कमरो", "zqप्रतिबंधित"] {
            assert!(!is_correct(w), "{w}");
        }
    }

    #[test]
    fn missing_dictionary_and_ignored_inputs_are_quiet() {
        let empty = AffixDict::default();
        assert!(is_correct_with(&empty, "किताबब"));
        assert!(install_dictionary("FLAG bogus\n", "1\nघर\n").is_err());
        let d = AffixDict::from_hunspell(test_dict::AFF, test_dict::DIC, &[]).unwrap();
        for w in ["", "2026", "१२", "२०२६", "क", "।", "English", "日本語", "ગુજરાતી"] {
            assert!(is_correct_with(&d, w), "{w}");
        }
        let no_ignore = crate::Options { ignore_numbers: false, ..Default::default() };
        assert!(check(&d, "१२", &no_ignore));
        assert!(check(&d, "2026", &no_ignore));
        assert!(!check(&d, "घरर१२", &no_ignore));
        assert!(check(&d, "घरर१२", &crate::Options::default()));
    }

    /// Composing a word (as every check does) splits a precomposed nukta letter into consonant
    /// and nukta, so a dictionary that lists either spelling still knows the word.
    #[test]
    fn nukta_letters_match_either_spelling() {
        crate::hold_dictionary_tests();
        // ज़मीन listed precomposed (U+095B), सड़क as ड and the nukta.
        install_dictionary("SET UTF-8\n", "2\n\u{095B}मीन\nसड\u{093C}क\n").unwrap();
        for w in ["\u{095B}मीन", "ज\u{093C}मीन", "स\u{095C}क", "सड\u{093C}क"] {
            assert!(crate::is_correct_in(w, crate::ProofLang::Hi), "{w:?}");
        }
        assert!(!crate::is_correct_in("ज\u{093C}मीनन", crate::ProofLang::Hi));
        test_dict::install();
    }

    /// A word listed with a joiner stays right when only its spelling without one is forbidden: the
    /// joiner is no other form of a nukta letter.
    #[test]
    fn a_listed_joiner_spelling_is_not_forbidden_by_the_plain_one() {
        let d = AffixDict::from_hunspell("SET UTF-8\nFORBIDDENWORD F\n", "2\nक्\u{200D}षण\nक्षण/F\n", &[]).unwrap();
        assert!(is_correct_with(&d, "क्\u{200D}षण"));
        assert!(!is_correct_with(&d, "क्षण"));
    }

    /// A loanword's nukta (`क़ ख़ ग़ ज़ फ़`) may be written or left out, whichever way the
    /// dictionary lists the word, in text as well; `ड़` and `ढ़` keep theirs, and a forbidden
    /// spelling stays wrong.
    #[test]
    fn loanword_nukta_is_optional() {
        // जरा listed plain, मज़ा with ज and the nukta, बाग़ with the precomposed ग़ (U+095A),
        // इज़्ज़त with two nuktas.
        let dic = "5\nजरा\nमज\u{093C}ा\nबा\u{095A}\nइज\u{093C}्ज\u{093C}त\nपढ\u{093C}ना\n";
        let d = AffixDict::from_hunspell("SET UTF-8\n", dic, &[]).unwrap();
        for w in ["ज\u{093C}रा", "\u{095B}रा", "मजा", "म\u{095B}ा", "बाग", "बाग\u{093C}", "इज्जत", "इज\u{093C}्जत", "ज\u{093C}रा-मजा"]
        {
            assert!(is_correct_with(&d, w), "{w:?}");
        }
        for w in ["पढना", "ज\u{093C}राा", "बागग"] {
            assert!(!is_correct_with(&d, w), "{w:?}");
        }
        let d = AffixDict::from_hunspell("SET UTF-8\nFORBIDDENWORD F\n", "4\nजरा\nज\u{093C}रा/F\nमज\u{093C}ा\nमजा/F\n", &[]).unwrap();
        assert!(!is_correct_with(&d, "ज\u{093C}रा"));
        assert!(!is_correct_with(&d, "मजा"));
        // Forbidden with the precomposed ज़ (U+095B) is forbidden typed as ज and the nukta too.
        let d = AffixDict::from_hunspell("SET UTF-8\nFORBIDDENWORD F\n", "2\nजरा\n\u{095B}रा/F\n", &[]).unwrap();
        assert!(!is_correct_with(&d, "ज\u{093C}रा"));
        // Also typed with a joiner, and in a mix of the two forms.
        assert!(!is_correct_with(&d, "ज\u{200D}\u{093C}रा"));
        let d = AffixDict::from_hunspell("SET UTF-8\nFORBIDDENWORD F\n", "2\nइज्जत\nइ\u{095B}्ज\u{093C}त/F\n", &[]).unwrap();
        assert!(!is_correct_with(&d, "इज\u{093C}्ज\u{093C}त"));
        // The plain spelling is not accepted through one form of ज़रा when the other is forbidden,
        // also when a conversion (y to र) applies.
        let aff = "SET UTF-8\nFORBIDDENWORD F\nICONV 1\nICONV y र\n";
        let d = AffixDict::from_hunspell(aff, "2\n\u{095B}रा\nज\u{093C}रा/F\n", &[]).unwrap();
        assert!(!is_correct_with(&d, "जरा"));
        assert!(!is_correct_with(&d, "जyा"));
        // A dictionary that lists a word in a mix of the two forms knows it without the nukta.
        let d = AffixDict::from_hunspell("SET UTF-8\n", "1\nइ\u{095B}्ज\u{093C}त\n", &[]).unwrap();
        assert!(is_correct_with(&d, "इज्जत"));
        // The other forms are those of the word as the dictionary reads it, without its IGNORE
        // characters: here the forbidden क़ख़ग़ is still forbidden typed with an x after क.
        let d =
            AffixDict::from_hunspell("SET UTF-8\nFORBIDDENWORD F\nIGNORE x\n", "2\nक\u{093C}\u{0959}ग\u{093C}\n\u{0958}ख\u{093C}ग\u{093C}/F\n", &[])
                .unwrap();
        assert!(!is_correct_with(&d, "कx\u{093C}ख\u{093C}ग\u{093C}"));
        // An IGNORE character that ICONV converts first is no ignored character: ज, x, nukta, रा
        // reads as जग़रा, not as ज़रा.
        let d = AffixDict::from_hunspell("SET UTF-8\nIGNORE x\nICONV 1\nICONV x ग\n", "1\nजरा\n", &[]).unwrap();
        assert!(!is_correct_with(&d, "जx\u{093C}रा"));
        // A conversion elsewhere in the word (y to र) does not hide a forbidden form.
        let aff = "SET UTF-8\nFORBIDDENWORD F\nIGNORE x\nICONV 1\nICONV y र\n";
        let d = AffixDict::from_hunspell(aff, "2\nक\u{093C}\u{0959}ग\u{093C}र\n\u{0958}ख\u{093C}ग\u{093C}र/F\n", &[]).unwrap();
        assert!(!is_correct_with(&d, "कx\u{093C}ख\u{093C}ग\u{093C}y"));
        // A conversion that matches another spelling of the word as typed applies to it: ज and the
        // nukta is the precomposed ज़, which reads as र here, so the word is ररा, listed or forbidden.
        let aff = "SET UTF-8\nFORBIDDENWORD F\nICONV 1\nICONV \u{095B} र\n";
        for (dic, want) in [("1\nररा\n", true), ("2\nजरा\nररा/F\n", false)] {
            let d = AffixDict::from_hunspell(aff, dic, &[]).unwrap();
            assert_eq!(is_correct_with(&d, "ज\u{093C}रा"), want, "{dic:?}");
        }
        // A loan letter with two nuktas is a slip, not the spelling with or without one.
        let d = AffixDict::from_hunspell("SET UTF-8\n", "1\nज\u{093C}रा\n", &[]).unwrap();
        assert!(!is_correct_with(&d, "ज\u{093C}\u{093C}रा"));
        // Also when the dictionary reads the two next to each other only without its IGNORE x.
        let d = AffixDict::from_hunspell("SET UTF-8\nIGNORE x\n", "1\nज\u{093C}रा\n", &[]).unwrap();
        assert!(!is_correct_with(&d, "ज\u{093C}x\u{093C}रा"));
        let d = AffixDict::from_hunspell("SET UTF-8\n", "1\nजरा\n", &[]).unwrap();
        assert!(!is_correct_with(&d, "\u{095B}\u{093C}रा"));
        // ज़ and `n` ड़, listed without the first nukta: accepted, unless that mix of forms is
        // forbidden. Above the cap not every mix is looked up, so no loanword spelling is tried.
        for (n, forbidden, want) in [(3, false, true), (3, true, false), (4, true, false)] {
            let rest = "\u{0921}\u{093C}".repeat(n);
            let other = if forbidden { format!("\u{095B}{rest}/F") } else { "घर".to_string() };
            let d = AffixDict::from_hunspell("SET UTF-8\nFORBIDDENWORD F\n", &format!("2\nज{rest}\n{other}\n"), &[]).unwrap();
            assert_eq!(is_correct_with(&d, &format!("ज\u{093C}{rest}")), want, "{n} {forbidden}");
        }
        // Nor one that would take the word above the cap: ज and four ड़ do not match ज़ and four ड़.
        let rest = "\u{0921}\u{093C}".repeat(4);
        let d = AffixDict::from_hunspell("SET UTF-8\nFORBIDDENWORD F\n", &format!("2\nज\u{093C}{rest}\n\u{095B}{rest}/F\n"), &[]).unwrap();
        assert!(!is_correct_with(&d, &format!("ज{rest}")));
        // A word with more nukta letters than are mixed in every way is still found all one way
        // or all the other.
        let d = AffixDict::from_hunspell("SET UTF-8\n", "1\nज\u{093C}ज\u{093C}ज\u{093C}ज\u{093C}ज\u{093C}\n", &[]).unwrap();
        assert!(is_correct_with(&d, "\u{095B}\u{095B}\u{095B}\u{095B}\u{095B}"));
        crate::hold_dictionary_tests();
        install_dictionary("SET UTF-8\n", dic).unwrap();
        let text = "ज\u{093C}रा मजा बाग।";
        let issues = crate::check_text(text, &[(0..text.len(), crate::ProofLang::Hi)]);
        assert!(issues.is_empty(), "{issues:?}");
        test_dict::install();
    }

    /// A vowel letter typed in parts (`अ` + `ा` for `आ`) gets one grammar issue with the word
    /// typed right, and no spelling mark unless the word is wrong once fixed, also with a nukta
    /// letter spelled the other way from the dictionary.
    #[test]
    fn vowel_letters_typed_in_parts_are_reported_once() {
        crate::hold_dictionary_tests();
        // आज़ाद listed with the precomposed ज़ (U+095B).
        install_dictionary("SET UTF-8\n", "4\nआज\nओर\nघर\nआ\u{095B}ाद\n").unwrap();
        let hi = |text: &str| crate::check_text(text, &[(0..text.len(), crate::ProofLang::Hi)]);
        // आज़ाद typed in parts and with ज and the nukta.
        for (text, word, fixed) in [("अाज घर", "अाज", "आज"), ("घर अोर", "अोर", "ओर"), ("अाज\u{093C}ाद घर", "अाज\u{093C}ाद", "आज\u{093C}ाद")]
        {
            let issues = hi(text);
            assert_eq!(issues.len(), 1, "{text:?}: {issues:?}");
            assert_eq!(issues[0].kind, crate::IssueKind::Grammar);
            assert_eq!(&text[issues[0].start..issues[0].end], word);
            assert_eq!(issues[0].suggestions, [fixed]);
            assert_eq!(issues[0].message, "भागों में लिखा गया स्वर");
        }
        let issues = hi("अाजज");
        assert!(issues.iter().any(|i| i.kind == crate::IssueKind::Spelling), "{issues:?}");
        assert!(issues.iter().any(|i| i.kind == crate::IssueKind::Grammar && i.suggestions == ["आजज"]), "{issues:?}");
        assert!(!is_correct("अाज\u{093C}ादद"));
        // A word added to the user dictionary typed in parts is still spelled right, and so is a
        // compound of it and a word right once its letter is fixed.
        assert!(!is_correct("नयाअोशब्द"));
        crate::add_word("नयाअोशब्द");
        assert!(is_correct("नयाअोशब्द"));
        assert!(is_correct("नयाअोशब्द-अाज"));
        assert!(!is_correct("नयाअोशब्द-अाजज"));
        // A part with a quote is looked up as typed, not trimmed.
        assert!(!is_correct("अाज-'घर"));
        crate::add_word("'आज");
        assert!(is_correct("नयाअोशब्द-'अाज"));
        // With a forbidden whole word, a compound typed in parts gets the answer the compound
        // typed right gets, and a nukta part spelled the other way is not rescued part by part.
        let d = AffixDict::from_hunspell("SET UTF-8\nFORBIDDENWORD F\n", "5\nआज\nघर\n\u{095B}मीन\nआज-घर/F\nआज-ज\u{093C}मीन/F\n", &[]).unwrap();
        for (typed, right) in [("अाज-घर", "आज-घर"), ("अाज-ज\u{093C}मीन", "आज-ज\u{093C}मीन")] {
            assert_eq!(is_correct_with(&d, typed), is_correct_with(&d, right), "{typed:?}");
        }
        assert!(!is_correct_with(&d, "अाज-ज\u{093C}मीन"));
        // Also when the whole word is forbidden with the precomposed ज़ and its part listed as जमीन.
        let d = AffixDict::from_hunspell("SET UTF-8\nFORBIDDENWORD F\n", "3\nआज\nजमीन\nआज-\u{095B}मीन/F\n", &[]).unwrap();
        assert!(!is_correct_with(&d, "आज-ज\u{093C}मीन"));
        assert!(!is_correct_with(&d, "अाज-ज\u{093C}मीन"));
        // A hyphenated word with no vowel letter typed in parts gets the plain check: with digits
        // checked, a part with one is not taken for a single letter.
        let digits = crate::Options { ignore_numbers: false, ..Default::default() };
        let d = AffixDict::from_hunspell("SET UTF-8\n", "2\nघर\nआज\n", &[]).unwrap();
        assert!(!check(&d, "घर-क१", &digits));
        // Nor is it when another part has its letter fixed; a part that is one letter once fixed is.
        assert!(!check(&d, "अाज-क१", &digits));
        assert!(check(&d, "अाज-घर", &digits));
        assert!(check(&d, "घर-अा", &digits));
        // With grammar checking off, nothing reports the parts, so spelling marks the word.
        install_dictionary("SET UTF-8\n", "1\nआज\n").unwrap();
        let text = "अाज";
        let issues = crate::check_text_with(text, &[(0..text.len(), crate::ProofLang::Hi)], &crate::Options::default(), false, false);
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert_eq!(issues[0].kind, crate::IssueKind::Spelling);
        assert!(crate::check_spelling_in("आज", crate::ProofLang::Hi).is_empty());
        assert_eq!(crate::check_spelling_in(text, crate::ProofLang::Hi).len(), 1);
        // A word the options accept (ignore words in UPPERCASE) stays unmarked.
        assert!(crate::check_spelling_in("ABCअाज", crate::ProofLang::Hi).is_empty());
        test_dict::install();
    }

    /// A zero-width joiner or non-joiner after a virama (`क्` U+200D `ष`) keeps the word whole, and
    /// the word is found under the dictionary's spelling, which has no joiner.
    #[test]
    fn words_with_joiners_are_one_word_and_spelled() {
        test_dict::install();
        for word in ["परीक्\u{200D}षण", "परीक्\u{200C}षण", "मित्\u{200D}रों"] {
            let text = format!("घर {word} पानी।");
            let at = text.find(word).unwrap();
            assert!(crate::words(&text).contains(&(at, at + word.len())), "{word:?}");
            assert!(is_correct(word), "{word:?}");
            let issues = crate::check_text(&text, &[(0..text.len(), crate::ProofLang::Hi)]);
            assert!(issues.is_empty(), "{word:?}: {issues:?}");
        }
        assert!(!is_correct("परीक्\u{200D}षणण"));
    }

    #[test]
    fn user_dictionary_applies() {
        test_dict::install();
        assert!(!is_correct("नयाशब्दहिंदी"));
        crate::add_word("नयाशब्दहिंदी");
        assert!(is_correct("नयाशब्दहिंदी"));
    }

    #[test]
    fn hindi_dispatch_messages_options_and_mixed_spans() {
        crate::hold_dictionary_tests();
        test_dict::install();
        assert!(crate::has_dictionary(Some("hi-IN")));
        assert!(crate::is_correct_for("किताबें", Some("hin")));
        // The danda ends the sentence and is no part of the word before it.
        let text = "बच्चे किताबब घर।";
        let issues = crate::check_text(text, &[(0..text.len(), crate::ProofLang::Hi)]);
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert_eq!(&text[issues[0].start..issues[0].end], "किताबब");
        assert_eq!(issues[0].message, "संभावित वर्तनी त्रुटि");
        assert_eq!(issues[0].lang, crate::ProofLang::Hi);
        let text = "घर this is is wrong";
        let issues = crate::check_text(text, &[(0..6, crate::ProofLang::Hi), (7..text.len(), crate::ProofLang::En)]);
        assert!(issues.iter().any(|i| i.lang == crate::ProofLang::En && i.message.starts_with("Repeated word")));
    }
}
