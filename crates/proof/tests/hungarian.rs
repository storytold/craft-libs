// SPDX-License-Identifier: MPL-2.0
//! Hungarian compatibility checks. Production dictionaries come from the hu Language pack and
//! are never committed here. The pack-level checks below run on a small invented pack and the
//! invented rows in data/hu (see its README); validation against an external corpus is pending
//! policy approval.
use craft_proof::affix::AffixDict;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

/// The packs folder is process-wide; the pack-level tests take turns.
static PACKS_FOLDER: Mutex<()> = Mutex::new(());

/// Invented spelling rules: vowel-harmony suffixes, a plural, free compounding and a ban.
const SYNTHETIC_AFF: &str = "SET UTF-8\nTRY aáeéiíoóöőuúüűbcdfghjklmnprstvyz\nREP 2\nREP j ly\nREP ly j\n\
COMPOUNDMIN 2\nCOMPOUNDFLAG Y\nFORBIDDENWORD X\nSFX A Y 1\nSFX A 0 ban .\nSFX E Y 1\nSFX E 0 ben .\nSFX K Y 1\nSFX K 0 ok .\n";
/// Invented word list for [`SYNTHETIC_AFF`].
const SYNTHETIC_DIC: &str = "10\nház/AY\nkert/EY\najtó/AY\nkapu/AY\nszék/EY\nfa/Y\nasszony/AK\nhely/E\nkassza\nházfa/X\n";
const VOWELS: &str = "aáeéiíoóöőuúüű";
const CONSONANTS: &str = "bcdfghjklmnprstvz";
const DIGRAPHS: [&str; 7] = ["cs", "gy", "ly", "ny", "sz", "ty", "zs"];

/// Invented Liang patterns: a break before the consonant (or two-letter consonant) that starts a
/// syllable, never inside a two-letter consonant.
fn synthetic_patterns() -> Vec<String> {
    let mut out = Vec::new();
    for v in VOWELS.chars() {
        out.extend(CONSONANTS.chars().map(|c| format!("1{c}{v}")));
        out.extend(DIGRAPHS.iter().map(|d| format!("1{d}{v}")));
    }
    out.extend(DIGRAPHS.iter().map(|d| format!("{}2{}", &d[..1], &d[1..])));
    out
}

/// Write the invented `hu` pack: spelling, a legacy `UTF-8`-headed TeX `hyphenation.pat`, and an
/// invented `hyphenation.nonstandard` that splits doubled two-letter consonants (`ssz` → `sz-sz`).
fn write_synthetic_pack(packs: &Path) {
    let hu = packs.join("hu");
    std::fs::create_dir_all(&hu).unwrap();
    std::fs::write(hu.join("pack.toml"), "locale = \"hu\"\nlicence = \"MIT\"\nname = \"Invented test pack\"\n").unwrap();
    std::fs::write(hu.join("spelling.aff"), SYNTHETIC_AFF).unwrap();
    std::fs::write(hu.join("spelling.dic"), SYNTHETIC_DIC).unwrap();
    let plain = synthetic_patterns();
    std::fs::write(hu.join("hyphenation.pat"), format!("UTF-8\n{}\n", plain.join(" "))).unwrap();
    let doubled = ["cs", "ly", "ny", "sz"].map(|d| format!("{0}5{1}/{1}=,1,1", &d[..1], d));
    std::fs::write(hu.join("hyphenation.nonstandard"), format!("UTF-8\n{}\n{}\n", plain.join("\n"), doubled.join("\n"))).unwrap();
}

/// The `word<TAB>value` rows of an invented data file.
fn rows(text: &str) -> Vec<(&str, &str)> {
    text.lines().filter(|l| !l.is_empty()).map(|l| l.split_once('\t').unwrap()).collect()
}

/// Regression: compound rule final suffix must match the rule.
#[test]
fn compound_rule_final_suffix_must_match_the_rule() {
    let aff = "SET UTF-8\nCOMPOUNDMIN 1\nCOMPOUNDRULE 1\nCOMPOUNDRULE AB\nCOMPOUNDFORBIDFLAG F\nFORBIDDENWORD X\nSFX S Y 1\nSFX S 0 -ok .\nSFX T Y 1\nSFX T 0 -bad/F .\n";
    let d = AffixDict::from_hunspell(aff, "5\n2/A\n6/BST\n7/S\n8/BSX\n6/CS\n", &[]).unwrap();
    for w in ["26-ok", "6-ok", "26-bad", "28-ok"] {
        assert!(d.check(w), "{w}");
    }
    for w in ["27-ok", "226-ok", "26-no", "8-ok"] {
        assert!(!d.check(w), "{w}");
    }
}

/// Regression: rule compounds only affix the last part and keep exclusions.
#[test]
fn rule_compounds_only_affix_the_last_part_and_keep_exclusions() {
    let aff = "SET UTF-8\nCOMPOUNDMIN 1\nCOMPOUNDRULE 1\nCOMPOUNDRULE A*B\nFORBIDDENWORD X\nSFX S Y 1\nSFX S 0 -ok .\n";
    let d = AffixDict::from_hunspell(aff, "4\n2/AS\n6/BS\n7/BXS\n26-bad/X\n", &[]).unwrap();
    assert!(d.check("226-ok"));
    // Like the recorded 28-ok case above, the terminal suffix is allowed in
    // rule compounds even when that stem's standalone form is forbidden.
    assert!(d.check("27-ok"));
    for w in ["2-ok6", "27", "7-ok", "26-bad", "226-no"] {
        assert!(!d.check(w), "{w}");
    }
    let banned = AffixDict::from_hunspell(aff, "3\n2/AS\n6/BS\n226-ok/X\n", &[]).unwrap();
    assert!(!banned.check("226-ok"), "an explicit whole-word ban still wins");
}

/// Regression: an installed pack's compounds, suffixes, bans, case, normalization and suggestions
/// give the verdicts written in data/hu (invented pack and rows).
#[test]
fn agrees_with_recorded_hunspell_verdicts_and_suggestions() {
    let _turn = PACKS_FOLDER.lock().unwrap_or_else(PoisonError::into_inner);
    let packs = tempfile::tempdir().unwrap();
    write_synthetic_pack(packs.path());
    craft_proof::packs::set_packs_dir(Some(packs.path().to_path_buf()));
    let lang = craft_proof::ProofLang::from_tag(Some("hu"));
    assert!(craft_proof::has_dictionary(Some("hu")), "hu pack was not loaded");
    let opts = craft_proof::Options { ignore_uppercase: false, ignore_numbers: false, ignore_internet: false };
    let mut mismatches = Vec::new();
    let mut verdicts = [0, 0];
    for text in [include_str!("data/hu/main.tsv"), include_str!("data/hu/focused.tsv"), include_str!("data/hu/extended.tsv")] {
        for (word, verdict) in rows(text) {
            let expected = verdict == "1";
            verdicts[usize::from(expected)] += 1;
            if craft_proof::is_correct_in_with(word, lang, &opts) != expected {
                mismatches.push(word);
            }
        }
    }
    let suggestions = rows(include_str!("data/hu/suggestions.tsv"));
    let missing: Vec<_> = suggestions
        .iter()
        .map(|&(typo, want)| (typo, want, craft_proof::suggest_in(typo, 8, lang)))
        .filter(|(_, want, got)| !got.iter().any(|s| s == want))
        .collect();
    craft_proof::packs::set_packs_dir(None);
    assert!(verdicts[0] > 0 && verdicts[1] > 0, "the rows hold both verdicts");
    assert!(mismatches.is_empty(), "spelling differences: {mismatches:?}");
    assert!(!suggestions.is_empty() && missing.is_empty(), "missing suggestions: {missing:?}");
}

/// Regression: an installed pack's `hyphenation.nonstandard` gives the breaks and display letters
/// written in data/hu (invented pack and rows), while its legacy `UTF-8`-headed
/// `hyphenation.pat` keeps working as the standard fallback.
#[test]
fn agrees_with_recorded_native_hyphenation() {
    let _turn = PACKS_FOLDER.lock().unwrap_or_else(PoisonError::into_inner);
    let packs = tempfile::tempdir().unwrap();
    write_synthetic_pack(packs.path());
    craft_proof::packs::set_packs_dir(Some(packs.path().to_path_buf()));
    let lang = craft_proof::ProofLang::from_tag(Some("hu"));
    let limits = craft_proof::hyphen::Limits { min_word: 2, ..Default::default() };
    let expected = rows(include_str!("data/hu/hyphen-native.tsv"));
    let differences: Vec<_> = expected
        .iter()
        .map(|&(word, want)| (word, want, craft_proof::hyphen::hyphenate_word_in(word, &limits, lang).replace('-', "=")))
        .filter(|(_, want, got)| want != got)
        .collect();
    let decomposed = craft_proof::hyphen::hyphenate_word_in("ko\u{308}nnyen", &limits, lang);
    let caps = craft_proof::hyphen::hyphenate_word_in("ASSZONY", &limits, lang);
    let caps_opt_in = craft_proof::hyphen::hyphen_opportunities_including_all_caps("ASSZONY", &limits, lang);

    std::fs::remove_file(packs.path().join("hu/hyphenation.nonstandard")).unwrap();
    craft_proof::packs::reload();
    let legacy = craft_proof::hyphen::hyphenate_word_in("asszony", &limits, lang);
    let legacy_plain = craft_proof::hyphen::hyphenate_word_in("kertkapu", &limits, lang);
    craft_proof::packs::set_packs_dir(None);

    assert!(!expected.is_empty() && differences.is_empty(), "hyphenation differences: {differences:?}");
    assert_eq!(decomposed, "ko\u{308}ny-nyen", "a decomposed word keeps its source spelling");
    assert_eq!(caps, "ASSZONY", "all-capital words need the explicit opt-in");
    assert_eq!(caps_opt_in, vec![craft_proof::hyphen::Opportunity { at: 2, suffix: "Z".into() }]);
    assert_eq!(legacy, "as-szony", "the standard file adds no display letters");
    assert_eq!(legacy_plain, "kert-ka-pu", "the UTF-8-headed standard file is read as TeX patterns");
}

/// Regression: review rule compounds preserve shared suggestion exclusions.
#[test]
fn review_rule_compounds_preserve_shared_suggestion_exclusions() {
    for directive in ["NOSUGGEST", "SUBSTANDARD"] {
        let aff = format!("SET UTF-8\nCOMPOUNDMIN 1\nCOMPOUNDRULE 1\nCOMPOUNDRULE AB\nFORBIDDENWORD X\n{directive} X\nSFX S Y 1\nSFX S 0 -ok .\n");
        let d = AffixDict::from_hunspell(&aff, "2\n2/A\n6/BSX\n", &[]).unwrap();
        assert!(d.check("26-ok"), "{directive}: ordinary compound checking");
        assert!(!d.can_suggest("26-ok"), "{directive}: the shared exclusion must survive");
    }
}

/// Regression: review keepcase applies only to the first rule compound part.
#[test]
fn review_keepcase_applies_only_to_the_first_rule_compound_part() {
    let aff = "SET UTF-8\nCOMPOUNDMIN 1\nCOMPOUNDRULE 1\nCOMPOUNDRULE AB\nKEEPCASE K\nSFX S Y 1\nSFX S 0 s .\n";
    let d = AffixDict::from_hunspell(aff, "2\nfoo/A\nbar/BKS\n", &[]).unwrap();
    assert!(d.check("Foobars"));
    let first_kept = AffixDict::from_hunspell(aff, "2\nfoo/AK\nbar/BS\n", &[]).unwrap();
    assert!(!first_kept.check("Foobars"));
}

/// Regression: review irrelevant suffix analyses do not hide the rule flag.
#[test]
fn review_irrelevant_suffix_analyses_do_not_hide_the_rule_flag() {
    let count = 280;
    let mut aff = format!("SET UTF-8\nCOMPOUNDMIN 1\nCOMPOUNDRULE 1\nCOMPOUNDRULE AB\nSFX S Y {count}\n");
    let mut dic = format!("{}\nab/A\n", count + 1);
    for i in 0..count {
        aff.push_str(&format!("SFX S x{i} s .\n"));
        dic.push_str(&format!("basex{i}/{}\n", if i + 1 == count { "BS" } else { "S" }));
    }
    let d = AffixDict::from_hunspell(&aff, &dic, &[]).unwrap();
    assert!(d.check("abbases"));
}

/// Regression: review unreachable tails do not exhaust rule compound analysis.
#[test]
fn review_unreachable_tails_do_not_exhaust_rule_compound_analysis() {
    let count = 800;
    let mut aff = format!("SET UTF-8\nCOMPOUNDMIN 1\nCOMPOUNDRULE 1\nCOMPOUNDRULE AB\nSFX S Y 1\nSFX S 0 -s .\nSFX Z Y {count}\n");
    for i in 0..count {
        aff.push_str(&format!("SFX Z z{i} 0 .\n"));
    }
    let first = "a".repeat(35);
    let d = AffixDict::from_hunspell(&aff, &format!("2\n{first}/A\nend/BS\n"), &[]).unwrap();
    assert!(d.check(&format!("{first}end-s")));
}

/// Regression: review other rule flags cannot hide the requested terminal flag.
#[test]
fn review_other_rule_flags_cannot_hide_the_requested_terminal_flag() {
    let count = 280;
    let mut aff =
        format!("SET UTF-8\nFLAG num\nCOMPOUNDMIN 1\nCOMPOUNDRULE 2\nCOMPOUNDRULE (1)(2)\nCOMPOUNDRULE (4)(3)\nSFX 30000 Y {}\n", count + 1);
    let mut dic = format!("{}\nab/1\n", count + 2);
    for i in 0..=count {
        aff.push_str(&format!("SFX 30000 x{i} s .\n"));
        dic.push_str(&format!("basex{i}/30000,{}\n", if i == count { 2 } else { 3 }));
    }
    let d = AffixDict::from_hunspell(&aff, &dic, &[]).unwrap();
    assert!(d.check("abbases"));
}
