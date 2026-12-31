//! An installed Language pack doesn't change where Indic words break: the akshara rules decide,
//! and only a pack's exception words override them (#9950).

use craft_proof::ProofLang;
use craft_proof::hyphen::{Limits, Source, hyphenate_word_in, installed_run_breaks, word_breaks_in};
use std::path::{Path, PathBuf};

struct Packs(PathBuf);
impl Drop for Packs {
    fn drop(&mut self) {
        craft_proof::packs::set_packs_dir(None);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn pack(dir: &Path, locale: &str, hyphenation: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("pack.toml"), format!("locale = '{locale}'\nlicence = 'MIT'\n")).unwrap();
    std::fs::write(dir.join("hyphenation.pat"), hyphenation).unwrap();
}

/// #9950: patterns that know every letter of a Gujarati, Hindi or Tamil word and break after its
/// virama, inside the conjunct, leave the word's breaks as they are without the pack. A pack's
/// exception word still wins, and `installed_run_breaks` reports only those exception words. The
/// pattern files are invented for this test.
#[test]
fn installed_indic_packs_keep_the_akshara_breaks() {
    let _lock = crate::packs_lock();
    let root = std::env::temp_dir().join(format!("craft-indic-packs-{}", std::process::id()));
    let _packs = Packs(root.clone());
    std::fs::create_dir_all(&root).unwrap();
    craft_proof::packs::set_packs_dir(Some(root.clone()));

    let lim = Limits::default();
    let cases = [
        (ProofLang::Gu, "gu", "પુસ્તક", "્1 પ ુ સ ત ક ગ જ ર ા ી \\hyphenation{ગુજ-રાતી પુસ્\u{200D}તક પુસ્\u{200D}ત-x}"),
        (ProofLang::Hi, "hi", "विद्यार्थी", "्1 व ि द य ा र थ ी"),
        (ProofLang::from_tag(Some("ta")), "ta", "அக்ஷரம்", "்1 அ க ஷ ர ம"),
    ];
    let without: Vec<_> = cases.iter().map(|(lang, _, word, _)| (hyphenate_word_in(word, &lim, *lang), word_breaks_in(word, *lang))).collect();
    for (_, locale, _, patterns) in &cases {
        pack(&root.join(locale), locale, patterns);
    }
    craft_proof::packs::reload();
    for ((lang, _, word, _), (shown, breaks)) in cases.iter().zip(&without) {
        assert_eq!(breaks.1, Source::Rules, "{word}");
        assert_eq!(&hyphenate_word_in(word, &lim, *lang), shown, "{word}");
        assert_eq!(&word_breaks_in(word, *lang), breaks, "{word}");
        assert_eq!(installed_run_breaks(word, *lang), None, "{word}");
    }

    // The exception word, not the rules (`ગુ-જ-રા-તી`).
    assert_eq!(word_breaks_in("ગુજરાતી", ProofLang::Gu), (vec![3], Source::Dictionary));
    assert_eq!(installed_run_breaks("ગુજરાતી", ProofLang::Gu), Some(vec![3]));
    // Also with a joiner in its conjunct (here: no break at all), through both entry points.
    assert_eq!(word_breaks_in("પુસ્\u{200D}તક", ProofLang::Gu), (vec![], Source::Dictionary));
    assert_eq!(installed_run_breaks("પુસ્\u{200D}તક", ProofLang::Gu), Some(vec![]));
    // A run mixing the script with Latin is not a Gujarati word, even when the pack lists it.
    assert_eq!(installed_run_breaks("પુસ્\u{200D}તx", ProofLang::Gu), None);
}

#[test]
fn installed_exceptions_match_canonically_equivalent_spellings() {
    let _lock = crate::packs_lock();
    let root = std::env::temp_dir().join(format!("craft-canonical-exception-packs-{}", std::process::id()));
    let _packs = Packs(root.clone());
    pack(&root.join("hi"), "hi", "1क \\hyphenation{\u{0958}-लम न\u{093C}-मन \u{0958}-सन क\u{093C}स-न}");
    pack(&root.join("fr"), "fr", "\u{00E9}1l \\hyphenation{\u{00E9}-lan e\u{0301}la-n \u{01F0}-abcd j\u{030C}ab-cd}");
    pack(&root.join("tr"), "tr", "1i \\hyphenation{İs-tan-bul ka-ta\u{0331}}");
    craft_proof::packs::set_packs_dir(Some(root));

    let cases = [("\u{0958}लम", 1), ("क\u{093C}लम", 2), ("\u{0929}मन", 1), ("न\u{093C}मन", 2), ("\u{0958}सन", 1), ("क\u{093C}सन", 3)];
    for (word, after) in cases {
        assert_eq!(installed_run_breaks(word, ProofLang::Hi), Some(vec![after]), "{word}");
        assert_eq!(word_breaks_in(word, ProofLang::Hi), (vec![after], Source::Dictionary), "{word}");
    }

    let lang = ProofLang::from_tag(Some("fr"));
    for (word, after) in [("\u{00E9}lan", 1), ("e\u{0301}lan", 2), ("j\u{030C}abcd", 2), ("J\u{030C}abcd", 2)] {
        assert_eq!(installed_run_breaks(word, lang), Some(vec![after]), "{word}");
        assert_eq!(word_breaks_in(word, lang), (vec![after], Source::Dictionary), "{word}");
    }

    for (word, stops) in [("İstanbul", [2, 5]), ("I\u{0307}stanbul", [3, 6])] {
        assert_eq!(installed_run_breaks(word, ProofLang::Tr), Some(stops.to_vec()), "{word}");
        assert_eq!(word_breaks_in(word, ProofLang::Tr), (stops.to_vec(), Source::Dictionary), "{word}");
    }
    let marked_turkish = "kata\u{0331}";
    assert_eq!(installed_run_breaks(marked_turkish, ProofLang::Tr), Some(vec![2]));
    assert_eq!(word_breaks_in(marked_turkish, ProofLang::Tr), (vec![2], Source::Dictionary));
}

/// A capital whose lowercase letter depends on the language or on its place in the word still finds the exception
/// word: the Turkish I with and without a dot, and a Greek sigma at the end. An entry written with the capital wins.
#[test]
fn installed_exceptions_match_capitals_with_a_special_lowercase() {
    let _lock = crate::packs_lock();
    let root = std::env::temp_dir().join(format!("craft-special-case-exception-packs-{}", std::process::id()));
    let _packs = Packs(root.clone());
    pack(&root.join("tr"), "tr", "1i \\hyphenation{is-tanbul i\u{0331}s-tan ırm-ak İz-mir izm-ir}");
    pack(&root.join("el"), "el", "1λ \\hyphenation{οδ-ος οδ-ος\u{0331} σα-σμος}");
    pack(&root.join("de"), "de", "1s \\hyphenation{str-aße}");
    craft_proof::packs::set_packs_dir(Some(root));

    let greek = ProofLang::from_tag(Some("el"));
    let cases = [
        ("istanbul", ProofLang::Tr, 2),
        ("İstanbul", ProofLang::Tr, 2),
        ("İSTANBUL", ProofLang::Tr, 2),
        ("I\u{0307}stanbul", ProofLang::Tr, 3),
        ("İ\u{0331}stan", ProofLang::Tr, 3),
        ("I\u{0331}\u{0307}stan", ProofLang::Tr, 4),
        ("Irmak", ProofLang::Tr, 3),
        ("IRMAK", ProofLang::Tr, 3),
        ("İzmir", ProofLang::Tr, 2),
        ("izmir", ProofLang::Tr, 3),
        ("ΟΔΟΣ", greek, 2),
        ("ΟΔΟΣ\u{0331}", greek, 2),
        ("ΣΑΣΜΟΣ", greek, 2),
        ("STRAẞE", ProofLang::De, 3),
    ];
    for (word, lang, after) in cases {
        assert_eq!(installed_run_breaks(word, lang), Some(vec![after]), "{word}");
        assert_eq!(word_breaks_in(word, lang), (vec![after], Source::Dictionary), "{word}");
    }
}

/// A Turkish I that forms one letter with a mark finds the same exception word as the I and the mark written apart, and
/// the break stays at its own character: with a dot below, an ogonek or a tilde below, with and without the dot above.
#[test]
fn installed_exceptions_match_a_turkish_capital_i_composed_with_a_mark() {
    let _lock = crate::packs_lock();
    let root = std::env::temp_dir().join(format!("craft-composed-i-exception-packs-{}", std::process::id()));
    let _packs = Packs(root.clone());
    let entries = "i\u{0323}s-tan i\u{0328}s-tan i\u{0330}s-tan i\u{0323}\u{0F73}s-tan ı\u{0323}rm-ak ı\u{0302}\u{0307}z-mir";
    pack(&root.join("tr"), "tr", &format!("1i \\hyphenation{{{entries}}}"));
    pack(&root.join("el"), "el", "1λ \\hyphenation{îο-ς}");
    craft_proof::packs::set_packs_dir(Some(root));

    // A word with a final sigma keeps the ordinary lowercase of an I with a mark.
    let greek = ProofLang::from_tag(Some("el"));
    assert_eq!(installed_run_breaks("ÎΟΣ", greek), Some(vec![2]));
    assert_eq!(word_breaks_in("ÎΟΣ", greek), (vec![2], Source::Dictionary));

    let cases = [
        ("I\u{0323}\u{0307}stan", 4),
        ("\u{1ECA}\u{0307}stan", 3),
        ("İ\u{0323}stan", 3),
        ("I\u{0328}\u{0307}stan", 4),
        ("\u{012E}\u{0307}stan", 3),
        ("I\u{0330}\u{0307}stan", 4),
        ("\u{1E2C}\u{0307}stan", 3),
        // Marks below that are one character or two.
        ("\u{1ECA}\u{0F73}\u{0307}stan", 4),
        ("\u{1ECA}\u{0F71}\u{0F72}\u{0307}stan", 5),
        ("I\u{0323}rmak", 4),
        ("\u{1ECA}rmak", 3),
        // A mark above the letter comes between the I and the dot, so the I has no dot of its own.
        ("I\u{0302}\u{0307}zmir", 4),
        ("\u{00CE}\u{0307}zmir", 3),
    ];
    for (word, after) in cases {
        let shown = word.escape_unicode();
        assert_eq!(installed_run_breaks(word, ProofLang::Tr), Some(vec![after]), "{shown}");
        assert_eq!(word_breaks_in(word, ProofLang::Tr), (vec![after], Source::Dictionary), "{shown}");
    }
}

/// In a word with a final sigma, a capital I with a dot above finds the same exception word however the I and its marks
/// are written. An entry that keeps the dot comes first.
#[test]
fn installed_exceptions_match_a_dotted_capital_i_before_a_final_sigma() {
    let _lock = crate::packs_lock();
    let root = std::env::temp_dir().join(format!("craft-dotted-i-final-sigma-packs-{}", std::process::id()));
    let _packs = Packs(root.clone());
    pack(&root.join("el"), "el", "1λ \\hyphenation{iο-ς i\u{0323}ο-ς iμ-ος i\u{0307}μο-ς}");
    craft_proof::packs::set_packs_dir(Some(root));

    let greek = ProofLang::from_tag(Some("el"));
    let cases = [
        ("IΟΣ", 2),
        ("İΟΣ", 2),
        ("I\u{0307}ΟΣ", 3),
        ("\u{1ECA}ΟΣ", 2),
        ("\u{1ECA}\u{0307}ΟΣ", 3),
        ("İ\u{0323}ΟΣ", 3),
        ("I\u{0323}\u{0307}ΟΣ", 4),
        ("IΜΟΣ", 2),
        ("İΜΟΣ", 3),
        ("I\u{0307}ΜΟΣ", 4),
    ];
    for (word, after) in cases {
        let shown = word.escape_unicode();
        assert_eq!(installed_run_breaks(word, greek), Some(vec![after]), "{shown}");
        assert_eq!(word_breaks_in(word, greek), (vec![after], Source::Dictionary), "{shown}");
    }
}

/// The patterns read a capital I and a combining dot above as they read `İ`, and the break stays at its own character.
/// Patterns that keep the dot, as Lithuanian spells an accented `i`, still match it.
#[test]
fn installed_patterns_match_a_decomposed_dotted_capital_i() {
    let _lock = crate::packs_lock();
    let root = std::env::temp_dir().join(format!("craft-dotted-i-pattern-packs-{}", std::process::id()));
    let _packs = Packs(root.clone());
    pack(&root.join("tr"), "tr", "iz1gara");
    pack(&root.join("lt"), "lt", "i\u{0307}\u{0301}1ra");
    craft_proof::packs::set_packs_dir(Some(root));

    let lithuanian = ProofLang::from_tag(Some("lt"));
    for word in ["i\u{0307}\u{0301}ra", "I\u{0307}\u{0301}ra"] {
        assert_eq!(installed_run_breaks(word, lithuanian), Some(vec![3]), "{}", word.escape_unicode());
    }

    for (word, after) in [("izgara", 2), ("İzgara", 2), ("I\u{0307}zgara", 3)] {
        let shown = word.escape_unicode();
        assert_eq!(installed_run_breaks(word, ProofLang::Tr), Some(vec![after]), "{shown}");
        assert_eq!(word_breaks_in(word, ProofLang::Tr), (vec![after], Source::Patterns), "{shown}");
    }
}

#[test]
fn installed_patterns_preserve_non_nfc_matches() {
    let _lock = crate::packs_lock();
    let root = std::env::temp_dir().join(format!("craft-non-nfc-patterns-{}", std::process::id()));
    let _packs = Packs(root.clone());
    pack(&root.join("el"), "el", "\u{1F71}1λφα \\hyphenation{α-\u{030A}λφα}");
    pack(&root.join("pt"), "pt", "j\u{030C}1abcd");
    craft_proof::packs::set_packs_dir(Some(root));

    let lang = ProofLang::from_tag(Some("el"));
    assert_eq!(word_breaks_in("\u{1F71}λφα", lang), (vec![1], Source::Patterns));
    assert_eq!(word_breaks_in("α\u{030A}λφα", lang), (vec![], Source::Dictionary));
    assert_eq!(installed_run_breaks("α\u{030A}λφα", lang), Some(vec![]));
    assert_eq!(word_breaks_in("J\u{030C}abcd", ProofLang::Pt), (vec![2], Source::Patterns));
}
