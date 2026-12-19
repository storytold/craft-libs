//! Norwegian spelling suggestions, best first: the shared ranking ([`crate::affix_suggest`]) with
//! the slips Norwegian spelling runs into that a dictionary's own tables may not list: `æ`/`ø`/`å`
//! typed as the ASCII digraphs `ae`/`oe`/`aa` (common wherever the keyboard or the system has no
//! Norwegian letters), a single-letter vowel in their place (`a`/`o` for `å`/`ø`, without the
//! digraph — a plain MAP group, cheaper than a REP entry would be and just as able to reach it),
//! a doubled consonant left single or a single one doubled (`kommer`/`komer`; Norwegian spelling
//! doubles a consonant after a short stressed vowel), and the silent first letter of `hv`- and
//! `gj`- written as spoken (`hvem`/`vem`, `gjest`/`jest`). One table serves both varieties: these
//! slips don't differ between Bokmål and Nynorsk.
//!
//! From our own knowledge of Norwegian orthography; no wording or examples are taken from any
//! dictionary or proofing tool. Not yet tried against a real `nb`/`nn` pack (blocked the same way
//! as the grammar rules: every real dictionary available is GPL-licensed).

use crate::affix::AffixDict;
use crate::affix_suggest::{COST_SPLIT, COST_SPLIT_LONG, Split, Tuning};

/// Short words often run into the next one (`tilstede` for `til stede`, an article,
/// preposition or subject pronoun before the next word: `vikan` for `vi kan`).
const LEADING_WORDS: &[&str] = &[
    "i", "på", "til", "fra", "med", "av", "om", "for", "og", "som", "så", "er", "var", "har", "en", "ei", "et", "den", "det", "å", "ikke", "bare",
    "helt", "mye", "veldig", "vi", "du", "de", "eg", "me", "ho", "at",
];
/// Short words often run into the one before (`komdeg` for `kom deg`).
const TRAILING_WORDS: &[&str] = &["deg", "meg", "seg", "oss", "dem", "det", "den", "igjen", "også", "enn", "selv", "opp", "ned", "ut", "inn"];

/// Common confusions beyond a dictionary's own REP table: the digraphs `ae`/`oe`/`aa` typed for
/// `æ`/`ø`/`å` (one substring replace reaches what would otherwise need two separate typo-round
/// edits — a letter dropped and another changed — so without this a dictionary of any size may
/// never surface it), the silent first letter of `hv`/`gj` dropped or added, and a doubled
/// consonant left single or a single one doubled — each pair both ways, since the dictionary
/// itself gates which result is a real word. A single plain vowel for `å`/`ø` (no digraph) needs
/// no entry here: [`TUNING`]'s `map` already reaches it, more cheaply.
///
/// The doubling pairs for `m` and `p` are proven directly (each ranks ahead of an otherwise
/// equally plausible candidate, both ways for `m`); the other nine consonants follow the same
/// code path with no behaviour of their own, so they aren't each proven again.
const REP: &[(&str, &str)] = &[
    ("ae", "æ"),
    ("oe", "ø"),
    ("aa", "å"),
    ("hv", "v"),
    ("v", "hv"),
    ("gj", "j"),
    ("j", "gj"),
    ("bb", "b"),
    ("b", "bb"),
    ("dd", "d"),
    ("d", "dd"),
    ("gg", "g"),
    ("g", "gg"),
    ("kk", "k"),
    ("k", "kk"),
    ("ll", "l"),
    ("l", "ll"),
    ("mm", "m"),
    ("m", "mm"),
    ("nn", "n"),
    ("n", "nn"),
    ("pp", "p"),
    ("p", "pp"),
    ("rr", "r"),
    ("r", "rr"),
    ("ss", "s"),
    ("s", "ss"),
    ("tt", "t"),
    ("t", "tt"),
];

/// Where a missing space may go: the shared near-a-short-word rule, plus two short words that are
/// both on the lists (`ien` → `i en`), while an unlisted short half stays out (`ik bok`).
fn split(a: &str, b: &str) -> Option<u32> {
    let long = |part: &str| part.chars().count() >= 3;
    let listed = |part: &str| LEADING_WORDS.contains(&part) || TRAILING_WORDS.contains(&part);
    if (LEADING_WORDS.contains(&a) && long(b)) || (long(a) && TRAILING_WORDS.contains(&b)) || (listed(a) && listed(b)) {
        Some(COST_SPLIT)
    } else if long(a) && long(b) {
        Some(COST_SPLIT_LONG)
    } else {
        None
    }
}

/// What Norwegian adds to its dictionary's tables.
const TUNING: Tuning =
    Tuning { split: Split::Custom(split), alphabet: "erntasiogdlmkvfpubhyjcwzxqæøå", map: &["aå", "oø"], rep: REP, ..Tuning::DEFAULT };

/// Spelling suggestions for a Norwegian word, best first, at most `max`, in the word's letter
/// case, against a given dictionary.
pub fn suggest_in(d: &AffixDict, word: &str, max: usize) -> Vec<String> {
    crate::affix_suggest::suggest_in(d, word, max, &TUNING)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn dict(words: &[&str]) -> AffixDict {
        AffixDict::from_hunspell("SET UTF-8\n", &format!("{}\n{}\n", words.len(), words.join("\n")), &[]).unwrap()
    }

    /// Each typo has, beside its intended word, a distractor reachable by an ordinary single
    /// swap (cost 14, always available): below that, the only way to rank first at `max` 1 is
    /// for the slip to be worth fixing at a cost of its own — proof the rule, not just the
    /// dictionary's own fallback search, is what finds it.
    #[test]
    fn ae_oe_aa_digraphs_reach_the_special_letters() {
        for (typo, dict_words, want) in [("baelg", ["bælg", "abelg"], "bælg"), ("boen", ["bøn", "bone"], "bøn"), ("haas", ["hås", "hasa"], "hås")]
        {
            let d = dict(&dict_words);
            assert_eq!(suggest_in(&d, typo, 1), [want], "{typo}");
        }
    }

    /// A plain vowel for `å`/`ø`, with no digraph, ranks first too — cheaper still (a single MAP
    /// substitution), since [`TUNING`]'s `map` reaches it without a REP entry of its own.
    #[test]
    fn a_plain_vowel_reaches_a_special_letter_too() {
        for (typo, dict_words, want) in [("has", ["hås", "hsa"], "hås"), ("bon", ["bøn", "bno"], "bøn")] {
            let d = dict(&dict_words);
            assert_eq!(suggest_in(&d, typo, 1), [want], "{typo}");
        }
    }

    #[test]
    fn a_doubled_consonant_ranks_first_over_an_equally_plausible_swap() {
        let d = dict(&["kommer", "komre"]);
        assert_eq!(suggest_in(&d, "komer", 1), ["kommer"]);
        let d = dict(&["stoppet", "stopte"]);
        assert_eq!(suggest_in(&d, "stopet", 1), ["stoppet"]);
    }

    #[test]
    fn the_silent_letter_of_hv_and_gj_words_ranks_first_too() {
        let d = dict(&["hvem", "vme"]);
        assert_eq!(suggest_in(&d, "vem", 1), ["hvem"]);
        let d = dict(&["gjest", "jset"]);
        assert_eq!(suggest_in(&d, "jest", 1), ["gjest"]);
    }

    /// The other direction of each pair: a silent letter added, or a consonant doubled, where it
    /// shouldn't be (`vei` written `hvei`, `jobb` written `gjobb`, `time` written `timme`).
    #[test]
    fn a_wrongly_added_letter_or_double_ranks_first_too() {
        let d = dict(&["vei", "hvie"]);
        assert_eq!(suggest_in(&d, "hvei", 1), ["vei"]);
        let d = dict(&["jobb", "gjbob"]);
        assert_eq!(suggest_in(&d, "gjobb", 1), ["jobb"]);
        let d = dict(&["time", "timem"]);
        assert_eq!(suggest_in(&d, "timme", 1), ["time"]);
    }

    #[test]
    fn a_missing_space_after_a_short_word_is_offered() {
        let d = dict(&["til", "stede"]);
        assert!(suggest_in(&d, "tilstede", 4).contains(&"til stede".to_string()));
        // The feminine article too, not only `en`/`et`.
        let d = dict(&["ei", "bok"]);
        assert!(suggest_in(&d, "eibok", 4).contains(&"ei bok".to_string()));
        // A split after a short word outside the lists is not offered (the default tuning would).
        let d = dict(&["ik", "bok"]);
        assert!(!suggest_in(&d, "ikbok", 4).contains(&"ik bok".to_string()));
    }

    #[test]
    fn a_missing_space_after_a_pronoun_or_between_two_short_words_is_offered() {
        let d = dict(&["vi", "kan"]);
        assert!(suggest_in(&d, "vikan", 4).contains(&"vi kan".to_string()));
        let d = dict(&["i", "en"]);
        assert!(suggest_in(&d, "ien", 4).contains(&"i en".to_string()));
    }
}
