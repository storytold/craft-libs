//! Agreement in Norwegian noun phrases: gender and number between a noun and the words that go
//! with it.
//!
//! The dictionaries record no gender, so a noun's gender is read from the definite form the
//! dictionary knows: common gender takes `-en` (`bilen`, `hagen`), neuter `-et` (`huset`,
//! `eplet`). A noun with both (`rommet`, the room, and `rommen`, the rum) or neither has no gender
//! here, and every rule stays quiet on it. Without a dictionary these rules are off.
//!
//! - **Indefinite article** (`en hus` → `et hus`, `et bil` → `en bil`, `ei eple` → `et eple`;
//!   Nynorsk `ein`/`ei`/`eit`). A common-gender noun takes `en`/`ein`, and also `ei` when the
//!   dictionary knows a feminine `-a` form of it (`boka`): `ei bok` stands, `ei bil` doesn't. A
//!   dictionary that records no `-a` forms at all can't tell, and `ei` stands before any
//!   common-gender noun there. A feminine noun the dictionary knows only in `-a` has no gender
//!   here and stays quiet. A word that is also a present-tense verb (`en bor i Oslo`, "one lives
//!   in Oslo") stays quiet, and so does `en`/`ein` ("one") before an infinitive with a word after it
//!   (`kan en hente det`) or a word with a participle in `-et` after a subordinator (`når en kom
//!   hjem`).
//! - **A possessive after a definite noun** (`bilen ditt` → `bilen din`, `huset min` → `huset
//!   mitt`, `bilene min` → `bilene mine`), where the possessive ends the phrase: one before
//!   another noun belongs to that noun (`kastet min ball`).
//! - **A definite noun after an indefinite article** (`et huset` → `et hus`, `en bilen` → `en
//!   bil`): the noun's own definite form, from the dictionary, is stripped to its indefinite one.
//! - **Adjective and article agreeing with the noun** (`et ny bil` → `en ny bil`, `en gammelt
//!   hus` → `et gammelt hus`), from a closed list of common regular adjectives with distinct
//!   common and neuter forms (`ny`/`nytt`, `stor`/`stort`). Adjectives whose forms coincide or
//!   are irregular (`liten`, words in `-ig`) are left out: a false correction there is likelier
//!   than a real one.
//! - **A distributive quantifier agreeing with its noun** (`hver biler` → `hver bil`, `hvert
//!   problemer` → `hvert problem`; Nynorsk `kvar`/`kvart`): `hver`/`hvert` take a singular noun,
//!   of the gender the ending gives, read the same way as the definite-form check, but from a
//!   noun's own indefinite plural (`-er`): `biler` (common or neuter) is `bil` plural.
//! - **A possessive before the noun** (`sin romaner` → `sine romaner`): the same agreement as
//!   the possessive after a definite noun, in the other word order and against an indefinite
//!   noun. Only the possessive itself is judged, directly before the noun; an adjective between
//!   them (`sin fine bil`) isn't, so the rule stays quiet there rather than risk a wrong fix.

use super::{FUNCTION_WORDS, Variety, issue, same_case, say};
use crate::affix::AffixDict;
use crate::{Issue, ProofLang};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gender {
    Common,
    Neuter,
}

/// The gender of the indefinite noun `base`, from the definite forms `d` knows.
fn gender(base: &str, d: &AffixDict) -> Option<Gender> {
    if base.chars().count() < 2 || !base.chars().all(char::is_lowercase) || !d.check(base) {
        return None;
    }
    let (common, neuter) = if base.ends_with('e') { (format!("{base}n"), format!("{base}t")) } else { (format!("{base}en"), format!("{base}et")) };
    match (d.check(&common), d.check(&neuter)) {
        (true, false) => Some(Gender::Common),
        (false, true) => Some(Gender::Neuter),
        _ => None,
    }
}

/// Does `d` show a gender for `w` as an indefinite noun (a definite `-en` or `-et` form, not both)?
pub(super) fn is_noun(w: &str, d: &AffixDict) -> bool {
    gender(w, d).is_some()
}

/// Is the word `ws[i]` in adjective position: followed by a noun (`en kort tur`), or by `og`,
/// `eller` or a comma and then a word other than a function word (`en kort og fin tur`, `en
/// god, snill mann`)? There it modifies what follows, and the agreement rules leave it alone.
pub(super) fn adjective_position(text: &str, ws: &[(usize, usize)], i: usize, d: &AffixDict) -> bool {
    let word = |j: usize| ws.get(j).and_then(|(s, e)| text.get(*s..*e));
    let gap = |j: usize| text.get(ws.get(j)?.1..ws.get(j + 1)?.0);
    let content = |j: usize| word(j).is_some_and(|w| !FUNCTION_WORDS.contains(&w.to_lowercase().as_str()));
    let (Some(g), Some(n)) = (gap(i), word(i + 1)) else { return false };
    if g == ", " {
        // `en kort, men fin tur`: `men` joins the adjectives like `og`.
        if n == "men" {
            return gap(i + 1) == Some(" ") && content(i + 2);
        }
        return content(i + 1);
    }
    if g != " " {
        return false;
    }
    if matches!(n, "og" | "eller") {
        return gap(i + 1) == Some(" ") && content(i + 2);
    }
    // A lowercase dictionary word that is no verb is a noun even when its gender is unreadable
    // (`en kort film`: `film` has both `-en` and `-et`; Nynorsk `ei kort stund`).
    let lower = n.to_lowercase();
    gender(n, d).is_some()
        || indefinite_form(n, d).is_some()
        || unreadable_noun(n, d)
        || (n == lower && d.check(n) && !FUNCTION_WORDS.contains(&n) && !is_finite_verb(n, d) && !is_present_verb(n, d))
}

/// A word `gender` can't read for its form, not a function word or a verb: a hyphenated word,
/// a capitalised one, an acronym or one with a digit (`e-post`, `SMS`, `4K-skjerm`). After
/// `en kort` it is a noun the adjective stands before, as a lowercase dictionary noun is.
fn unreadable_noun(n: &str, d: &AffixDict) -> bool {
    let lower = n.to_lowercase();
    n.chars().next().is_some_and(char::is_alphanumeric)
        && !FUNCTION_WORDS.contains(&lower.as_str())
        && (n.contains('-') || n.chars().any(|c| c.is_uppercase() || c.is_ascii_digit()))
        && !is_present_verb(&lower, d)
}

/// Is `w` a superlative or an ordinal (`beste`, `neste`, `femte`, `tiende`), which stand before a
/// noun or for one (`sitt beste`, `hvert femte år`) and don't agree like a noun?
fn superlative_or_ordinal(w: &str) -> bool {
    w.ends_with("ste") || w.ends_with("nde") || ORDINALS.contains(&w)
}

/// Ordinals that don't end in `-ste` or `-nde`.
const ORDINALS: &[&str] = &["andre", "tredje", "fjerde", "femte", "sjette"];

/// Is `w` also a present-tense verb (`bor` of `bo`, `leser` of `lese`)?
fn is_present_verb(w: &str, d: &AffixDict) -> bool {
    w.strip_suffix('r').is_some_and(|stem| stem.chars().count() >= 2 && d.check(stem))
}

/// Is `w` an indefinite article in `v` (`en`/`ei`/`et`; Nynorsk `ein`/`ei`/`eit`)?
fn is_indefinite_article(w: &str, v: Variety) -> bool {
    matches!((v, w), (Variety::Bokmal, "en" | "ei" | "et") | (Variety::Nynorsk, "ein" | "ei" | "eit"))
}

/// Does `d` know `noun` as a feminine noun, by a definite form in `-a` (`boka`, `jenta`)? A
/// masculine noun has none (`bilen`, no `bila`), so `ei bil` is wrong and `ei bok` isn't.
fn has_feminine_form(noun: &str, d: &AffixDict) -> bool {
    // An `-a` that is a verb's past tense (`fiska` of `fiske`) never gets here: only verbs with an
    // `-et` past too have one (`fisket`), and that makes the noun's gender unknown to [`gender`].
    let stem = noun.strip_suffix('e').unwrap_or(noun);
    d.check(&format!("{stem}a"))
}

/// Feminine definite forms of common nouns. A dictionary that knows none of them doesn't record
/// `-a` forms at all (a conservative Bokmål one), and there a missing `boka` says nothing about
/// `ei bok`.
const FEMININE_SAMPLES: &[&str] = &["boka", "jenta", "dama", "kua", "hytta", "sola", "kona", "døra", "jorda", "natta"];

/// Does the written `article` fit before `noun` of gender `g` in `v`? Those [`article_set`]
/// offers, and `ei` before any common-gender noun when `d` records no feminine forms to judge it
/// by ([`FEMININE_SAMPLES`]).
fn article_fits(v: Variety, g: Gender, noun: &str, d: &AffixDict, article: &str) -> bool {
    article_set(v, g, noun, d).contains(&article) || (article == "ei" && g == Gender::Common && !FEMININE_SAMPLES.iter().any(|w| d.check(w)))
}

/// The indefinite articles that can stand before the noun `noun` of gender `g` in `v`, the first
/// the one to suggest: `en`/`ein` before a common-gender noun, with `ei` besides only when the
/// dictionary knows a feminine `-a` form of it; `et`/`eit` before a neuter one.
fn article_set(v: Variety, g: Gender, noun: &str, d: &AffixDict) -> Vec<&'static str> {
    let nynorsk = v == Variety::Nynorsk;
    match g {
        Gender::Neuter => vec![if nynorsk { "eit" } else { "et" }],
        Gender::Common => {
            let mut set = vec![if nynorsk { "ein" } else { "en" }];
            if has_feminine_form(noun, d) {
                set.push("ei");
            }
            set
        }
    }
}

/// `en hus` → `et hus`.
fn articles(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, d: &AffixDict, out: &mut Vec<Issue>) {
    for (k, pair) in ws.windows(2).enumerate() {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(w0), Some(gap), Some(w1)) = (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1)) else { continue };
        if gap != " " || FUNCTION_WORDS.contains(&w1) || is_present_verb(w1, d) {
            continue;
        }
        // Before a noun `w1` is an adjective (`en kort tur`, `en lys idé`), whatever noun it
        // also is: the noun after it decides the article ([`adjective_gender`]).
        if adjective_position(text, ws, k + 1, d) {
            continue;
        }
        // `en dyr ny bil`, `en lys rød kveld`: a noun-adjective with another plain word after it
        // is one of a row of adjectives.
        let more_follows = ws.get(k + 2).is_some_and(|(s, e)| {
            text.get(*b1..*s) == Some(" ") && text.get(*s..*e).is_some_and(|n| n.chars().all(char::is_lowercase) && !FUNCTION_WORDS.contains(&n))
        });
        if more_follows && ADJECTIVE_PAIRS.iter().any(|(c, n)| *c == w1 || *n == w1) {
            continue;
        }
        let article = w0.to_lowercase();
        if !is_indefinite_article(&article, v) {
            continue;
        }
        // `Her kan en hente det`, `Når ein skriv ein tekst`: `en`/`ein` is "one", and `w1` a verb,
        // an infinitive or a bare stem, that only looks like a neuter noun by its participle.
        let verb =
            super::infinitive::is_verb_infinitive(w1, v, d) || (!w1.ends_with('e') && super::infinitive::is_verb_infinitive(&format!("{w1}e"), v, d));
        // Only with a word after it (`Han fikk en mål.` is a noun), and `en` after a subordinator
        // before any `-et` word is "one" with a strong past tense (`Når en kom hjem`).
        let word_follows = ws.get(k + 2).is_some_and(|(s, _)| text.get(*b1..*s) == Some(" "));
        let subordinated = k.checked_sub(1).and_then(|p| ws.get(p)).and_then(|(s, e)| text.get(*s..*e)).is_some_and(|b| {
            matches!(
                b.to_lowercase().as_str(),
                "da" | "når" | "hvis" | "før" | "som" | "at" | "mens" | "siden" | "fordi" | "dersom" | "ifall" | "om" | "naar"
            )
        });
        if matches!(article.as_str(), "en" | "ein")
            && ((verb && word_follows) || (subordinated && w1.chars().all(char::is_lowercase) && d.check(&format!("{w1}et"))))
        {
            continue;
        }
        let Some(g) = gender(w1, d) else { continue };
        if article_fits(v, g, w1, d, &article) {
            continue;
        }
        let fixes = article_set(v, g, w1, d);
        let suggestions: Vec<String> = fixes.iter().map(|f| format!("{} {w1}", same_case(w0, f))).collect();
        let first = suggestions.first().cloned().unwrap_or_default();
        let message = say(
            v,
            &format!("Artikkelen må ha samme kjønn som substantivet: «{first}»"),
            &format!("Artikkelen må ha same kjønn som substantivet: «{first}»"),
        );
        out.push(issue(*a0, *b1, message, suggestions, lang));
    }
}

/// Is `w` a present-tense verb (`bor` of `bo`, `skriver` of `skrive`) and not a noun plural that
/// looks like one (`hager` of `hage`, `epler` of `eple`)? Like [`is_present_verb`], but a stem in
/// `-e` must show it is a verb: its imperative (`skriv`, `kast`, the stem without `-e`) or a past
/// tense in `-te`/`-de`, or an imperative without a doubled consonant (`kom` of `komme`). A noun in `-e` has none of these (`hag`, `epl`); `-et` is left out as
/// evidence, since a neuter noun's definite form looks the same (`eplet`).
fn is_finite_verb(w: &str, d: &AffixDict) -> bool {
    let Some(stem) = w.strip_suffix('r').filter(|s| s.chars().count() >= 2 && d.check(s)) else { return false };
    let Some(base) = stem.strip_suffix('e') else { return true };
    // An imperative drops a doubled consonant (`kom` of `komme`, `glem` of `glemme`).
    let undoubled = || {
        let mut it = base.chars().rev();
        let (last, before) = (it.next(), it.next());
        last.is_some_and(|c| Some(c) == before && !"aeiouyæøå".contains(c))
            && base.get(..base.len() - last.map_or(0, char::len_utf8)).is_some_and(|b| d.check(b))
    };
    base.chars().count() >= 2 && (d.check(base) || undoubled() || ["te", "de"].iter().any(|e| d.check(&format!("{base}{e}"))))
}

/// The category 0/1/2 an indefinite noun `w` takes ([`POSSESSIVES`]' and [`QUANTIFIER_PAIRS`]'
/// index), with the gender that decided it (always the noun's own, even for the plural) and the
/// noun's singular: common singular, neuter singular, or plural, read the same way as [`gender`],
/// but from the noun's own indefinite plural suffix (`-er` of `bil`, `-r` of `hage`, either
/// gender) instead of a definite one. `None` for a noun of both genders, neither, or capitalized
/// ([`gender`] itself refuses those).
fn indefinite_form(w: &str, d: &AffixDict) -> Option<(usize, Gender, String)> {
    // A noun in `-er` with a definite singular of its own (`seier`, `seieren`) is singular, even
    // when its stem is another noun (`sei`).
    if let Some(g) = gender(w, d) {
        return Some((if g == Gender::Common { 0 } else { 1 }, g, w.to_string()));
    }
    for base in [w.strip_suffix("er"), w.strip_suffix('r')].into_iter().flatten() {
        if let Some(g) = gender(base, d) {
            return Some((2, g, base.to_string()));
        }
    }
    None
}

/// Quantifiers with a common and a neuter singular form, both varieties (`hver`/`hvert`,
/// Nynorsk `kvar`/`kvart`). No plural form of their own: a plural noun is always wrong after one.
const QUANTIFIER_PAIRS: &[(&str, &str)] = &[("hver", "hvert")];
const QUANTIFIER_PAIRS_NN: &[(&str, &str)] = &[("kvar", "kvart")];

/// `hvert problemer` → `hvert problem`.
fn quantifier_number(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, d: &AffixDict, out: &mut Vec<Issue>) {
    let pairs: &[(&str, &str)] = if v == Variety::Nynorsk { QUANTIFIER_PAIRS_NN } else { QUANTIFIER_PAIRS };
    for (k, pair) in ws.windows(2).enumerate() {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(w0), Some(gap), Some(w1)) = (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1)) else { continue };
        if gap != " " || FUNCTION_WORDS.contains(&w1) || is_finite_verb(w1, d) {
            continue;
        }
        // `hvert femte år`, `hver nye bil`: an ordinal or adjective before the noun.
        if superlative_or_ordinal(w1) || adjective_position(text, ws, k + 1, d) {
            continue;
        }
        let lower0 = w0.to_lowercase();
        let Some((q, written)) = pairs.iter().find_map(|q @ (c, n)| {
            if *c == lower0 {
                Some((q, 0))
            } else if *n == lower0 {
                Some((q, 1))
            } else {
                None
            }
        }) else {
            continue;
        };
        let Some((noun, g, singular)) = indefinite_form(w1, d) else { continue };
        if noun == written {
            continue;
        }
        let correct_quantifier = if g == Gender::Common { q.0 } else { q.1 };
        let correct_noun = if noun == 2 { singular.as_str() } else { w1 };
        let fixed = format!("{} {correct_noun}", same_case(w0, correct_quantifier));
        let message = say(
            v,
            &format!("Kvantoren må samsvare med substantivet i kjønn og tall: «{fixed}»"),
            &format!("Kvantoren må samsvara med substantivet i kjønn og tal: «{fixed}»"),
        );
        out.push(issue(*a0, *b1, message, vec![fixed], lang));
    }
}

/// `sin romaner` → `sine romaner`: a possessive directly before an indefinite noun agrees with
/// it, like [`possessives`] but in the other word order. An adjective between them isn't judged.
fn prenominal_possessives(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, d: &AffixDict, out: &mut Vec<Issue>) {
    for (k, pair) in ws.windows(2).enumerate() {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(w0), Some(gap), Some(w1)) = (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1)) else { continue };
        if gap != " " || FUNCTION_WORDS.contains(&w1) || is_finite_verb(w1, d) {
            continue;
        }
        let lower0 = w0.to_lowercase();
        let Some((person, written)) = POSSESSIVES.iter().find_map(|p| p.iter().position(|f| *f == lower0).map(|i| (p, i))) else {
            continue;
        };
        // `et 30 min møte`: `min` after a number is minutes.
        if lower0 == "min" && text.get(..*a0).is_some_and(|t| t.trim_end().ends_with(|c: char| c.is_ascii_digit())) {
            continue;
        }
        // The word before, in the same phrase: not across a sentence end (`Hun kjøpte huset. Sin
        // romaner solgte godt`).
        let before = k
            .checked_sub(1)
            .and_then(|p| ws.get(p))
            .filter(|(_, e)| text.get(*e..*a0).is_some_and(horizontal_space))
            .and_then(|(s, e)| text.get(*s..*e));
        // `I vår åpner butikken`: `vår` is also the season.
        if lower0 == "vår"
            && before.is_some_and(|b| {
                matches!(b.to_lowercase().as_str(), "i" | "hver" | "til" | "sist" | "neste" | "denne" | "forrige" | "før" | "siden" | "om" | "ifjor")
            })
        {
            continue;
        }
        // `vårt neste møte`, `sitt beste`: a superlative or ordinal, or an adjective before the noun.
        if superlative_or_ordinal(w1) || adjective_position(text, ws, k + 1, d) {
            continue;
        }
        // `min gode gamle venn`: a `-e` word with another plain word after it may be one adjective
        // in a row of them, whatever noun it also is (`et gode`). Left quiet in `sin eple raskt`
        // too: nothing tells the two apart without a tagger.
        if w1.ends_with('e')
            && ws.get(k + 2).is_some_and(|(s, e)| {
                text.get(*b1..*s) == Some(" ")
                    && text.get(*s..*e).is_some_and(|n| n.chars().all(char::is_lowercase) && !FUNCTION_WORDS.contains(&n) && !is_finite_verb(n, d))
            })
        {
            continue;
        }
        let Some((wanted, _, _)) = indefinite_form(w1, d) else { continue };
        // `Huset mitt brann ned`, `ga barnet sitt mat`: after a definite noun the possessive is
        // that noun's ([`possessives`]), not the next word's.
        if before.is_some_and(|b| definite_form(&b.to_lowercase(), d).is_some()) {
            continue;
        }
        // A neuter noun is its own plural (`sine hus`, `sine problem`, next to `problemer`), and so is
        // a common one without a plural ending (`sko`).
        let own_plural = wanted == 1 || (!d.check(&format!("{w1}er")) && !d.check(&format!("{w1}r")));
        if wanted == written || (written == 2 && own_plural) {
            continue;
        }
        let Some(fixed) = person.get(wanted).map(|f| same_case(w0, f)) else { continue };
        let message = say(
            v,
            &format!("Eiendomsordet må samsvare med substantivet: «{fixed} {w1}»"),
            &format!("Eigedomsordet må samsvara med substantivet: «{fixed} {w1}»"),
        );
        out.push(issue(*a0, *b0, message, vec![fixed], lang));
    }
}

/// The noun `base` of a definite-form noun `w`, and whether `w` is also a past tense (`kastet`): common (`-en`), neuter (`-et`), whichever
/// definite suffix `w` ends in, when `d` knows `base` with that gender. The plural (`-ene`)
/// isn't a case for an indefinite article and isn't judged here.
fn definite_noun(w: &str, d: &AffixDict) -> Option<(String, Gender, bool)> {
    if w.chars().count() < 3 || !w.chars().all(char::is_lowercase) {
        return None;
    }
    // A noun in `-e` takes only `-n` or `-t` (`hagen`, `eplet`), like [`gender`] reads it.
    for (suffix, g) in [("en", Gender::Common), ("n", Gender::Common), ("et", Gender::Neuter), ("t", Gender::Neuter)] {
        let Some(base) = w.strip_suffix(suffix) else { continue };
        if suffix.len() == 1 && !base.ends_with('e') {
            continue;
        }
        if gender(base, d) != Some(g) {
            continue;
        }
        // `kastet` is also the past tense of `kaste` (a verb the dictionary knows).
        // `åpnet` is the same for a verb in `-e` (`åpne`, `åpner`) whose participle `-et` reads as `base` + `-t`.
        let participle = g == Gender::Neuter && suffix == "t" && base.ends_with('e') && d.check(&format!("{base}r"));
        let past_tense = (g == Gender::Neuter && suffix == "et" && d.check(&format!("{base}e"))) || participle;
        return Some((base.to_string(), g, past_tense));
    }
    None
}

/// Adjectives in `-en` that look like a definite noun (`liten` of `lit`), both varieties.
const ADJECTIVES_IN_EN: &[&str] = &[
    "liten",
    "sulten",
    "åpen",
    "open",
    "moden",
    "mogen",
    "voksen",
    "vaksen",
    "egen",
    "eigen",
    "sliten",
    "våken",
    "vaken",
    "doven",
    "beskjeden",
    "sjelden",
    "kristen",
];

/// A gap of spaces or tabs only, one or more (`kastet  ballen` reads like `kastet ballen`).
fn horizontal_space(gap: &str) -> bool {
    !gap.is_empty() && gap.chars().all(|c| c == ' ' || c == '\t')
}

/// `et huset` → `et hus`: a definite noun can't follow an indefinite article.
fn definiteness(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, d: &AffixDict, out: &mut Vec<Issue>) {
    for (k, pair) in ws.windows(2).enumerate() {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(w0), Some(gap), Some(w1)) = (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1)) else { continue };
        if gap != " " || !is_indefinite_article(&w0.to_lowercase(), v) {
            continue;
        }
        if FUNCTION_WORDS.contains(&w1.to_lowercase().as_str()) {
            continue;
        }
        let Some((base, g, past_tense)) = definite_noun(w1, d) else { continue };
        // `et laken`, `et bekken`: a noun in `-en` of its own that fits the article; `en liten`:
        // an adjective in `-en`.
        let article = w0.to_lowercase();
        let own_fits = gender(w1, d).is_some_and(|own| article_fits(v, own, w1, d, &article));
        if own_fits || ADJECTIVES_IN_EN.contains(&w1) {
            continue;
        }
        // A past tense before another word may be a participle (`et kastet anker`) or a verb
        // after `en` as "one" (`en kastet ballen`); before punctuation or a function word it can
        // only be the noun (`et kastet.`, `et huset i går`).
        let next = ws.get(k + 2).and_then(|(s, e)| Some((text.get(*b1..*s)?, text.get(*s..*e)?)));
        // An object pronoun after it (`Hvis en kastet den`) shows the verb too.
        let object_follows = next.is_some_and(|(g, n)| {
            horizontal_space(g) && matches!(n.to_lowercase().as_str(), "den" | "det" | "ham" | "henne" | "dem" | "meg" | "deg" | "oss" | "seg")
        });
        if past_tense && (object_follows || next.is_some_and(|(g, n)| horizontal_space(g) && !FUNCTION_WORDS.contains(&n.to_lowercase().as_str()))) {
            continue;
        }
        // Before a noun, or `og` and another adjective, `w1` is an adjective (`en liten gutt`,
        // though `lit` is a noun too; `en beskjeden og rolig mann`).
        if adjective_position(text, ws, k + 1, d) {
            continue;
        }
        let article = same_case(w0, article_set(v, g, &base, d).first().unwrap_or(&"en"));
        let fixed = format!("{article} {base}");
        let message = say(
            v,
            &format!("Etter ubestemt artikkel skal substantivet stå i ubestemt form: «{fixed}»"),
            &format!("Etter ubestemt artikkel skal substantivet stå i ubestemt form: «{fixed}»"),
        );
        out.push(issue(*a0, *b1, message, vec![fixed], lang));
    }
}

/// Common regular adjectives with distinct common and neuter forms, both varieties. Adjectives
/// whose forms coincide (`rolig`, most in `-ig`/`-lig`) or are irregular (`liten`) are left out.
const ADJECTIVE_PAIRS: &[(&str, &str)] = &[
    ("ny", "nytt"),
    ("stor", "stort"),
    ("gammel", "gammelt"),
    ("lang", "langt"),
    ("god", "godt"),
    ("fri", "fritt"),
    ("varm", "varmt"),
    ("kald", "kaldt"),
    ("rask", "raskt"),
    ("sterk", "sterkt"),
    ("svak", "svakt"),
    ("rund", "rundt"),
    ("flat", "flatt"),
    ("åpen", "åpent"),
    ("sulten", "sultent"),
    ("moden", "modent"),
    ("ren", "rent"),
    ("tom", "tomt"),
    ("lys", "lyst"),
    ("mørk", "mørkt"),
    ("dyr", "dyrt"),
    ("vakker", "vakkert"),
    ("sunn", "sunt"),
    ("grønn", "grønt"),
    ("hvit", "hvitt"),
    ("tynn", "tynt"),
    ("tykk", "tykt"),
    ("vond", "vondt"),
    ("sann", "sant"),
    ("falsk", "falskt"),
];

/// Nynorsk's own spelling of a few of [`ADJECTIVE_PAIRS`]' adjectives.
const ADJECTIVE_PAIRS_NN: &[(&str, &str)] = &[("gammal", "gammalt")];

/// `et ny bil` → `en ny bil`; `en gammelt hus` → `et gammelt hus`.
fn adjective_gender(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, d: &AffixDict, out: &mut Vec<Issue>) {
    let own = if v == Variety::Nynorsk { ADJECTIVE_PAIRS_NN } else { &[] };
    for (k, t) in ws.windows(3).enumerate() {
        let [(a0, b0), (a1, b1), (a2, b2)] = t else { continue };
        let (Some(w0), Some(g0), Some(w1), Some(g1), Some(w2)) =
            (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1), text.get(*b1..*a2), text.get(*a2..*b2))
        else {
            continue;
        };
        if g0 != " " || g1 != " " || !is_indefinite_article(&w0.to_lowercase(), v) || w2.chars().count() < 2 || !w2.chars().all(char::is_lowercase) {
            continue;
        }
        let Some((common_form, neuter_form)) = ADJECTIVE_PAIRS.iter().chain(own).find(|(c, n)| *c == w1 || *n == w1) else { continue };
        let Some(g) = gender(w2, d) else { continue };
        // `så et lys blinke`: an infinitive after a noun that is also an adjective.
        if super::infinitive::is_verb_infinitive(w2, v, d) {
            continue;
        }
        // `en ny lys idé`: before a noun `w2` is a second adjective, not the head noun.
        if adjective_position(text, ws, k + 2, d) {
            continue;
        }
        // `Et dyr har fire bein`, `et lys ved vinduet`: `w1` is a noun there, not an adjective.
        if FUNCTION_WORDS.contains(&w2) || is_finite_verb(w2, d) || is_present_verb(w2, d) {
            continue;
        }
        // `Et dyr døde i skogen`, `Et dyr løp over veien`, `Et dyr fant mat`: `w1` is itself a noun
        // (`dyr`, `lys`), so `w2` after it may be its verb, whatever noun it also is (`løp`, `fant`).
        if gender(w1, d).is_some() {
            continue;
        }
        let correct_adj = if g == Gender::Common { common_form } else { neuter_form };
        // Keep the written article when it fits (`ei ny bok`): only the adjective may be wrong.
        let written_article = w0.to_lowercase();
        let articles = article_set(v, g, w2, d);
        let article_fits = article_fits(v, g, w2, d, &written_article);
        let correct_article = if article_fits { w0.to_string() } else { same_case(w0, articles.first().unwrap_or(&"en")) };
        if w1 == *correct_adj && article_fits {
            continue;
        }
        let fixed = format!("{correct_article} {correct_adj} {w2}");
        let message = say(
            v,
            &format!("Artikkelen og adjektivet må ha samme kjønn som substantivet: «{fixed}»"),
            &format!("Artikkelen og adjektivet må ha same kjønn som substantivet: «{fixed}»"),
        );
        out.push(issue(*a0, *b2, message, vec![fixed], lang));
    }
}

/// Auxiliaries a participle follows (`har kastet`, `ble solgt`), both varieties.
const AUXILIARIES: &[&str] = &["har", "hadde", "ha", "er", "var", "ble", "blir", "blitt", "vart", "vert", "blei", "fått", "får", "fikk", "fekk"];

/// Common finite verbs that start the rest of a clause after its subject (`Bilen ditt står ute`):
/// after one, a possessive ends its phrase. A closed list, since without a tagger a word after the
/// possessive may as well be its noun (`kastet min ball`).
const CLAUSE_VERBS: &[&str] = &[
    "står", "sto", "stod", "ligg", "ligger", "lå", "sitter", "sit", "satt", "går", "gjekk", "gikk", "kommer", "kjem", "kom", "virker", "verkar",
    "fungerer", "trenger", "treng", "koster", "kostar", "kosta", "kostet",
];

/// The possessive forms of one person: common singular, neuter singular, plural (`min`, `mitt`,
/// `mine`). The feminine `mi` goes with `-a` nouns (`boka mi`), which aren't judged here.
const POSSESSIVES: &[[&str; 3]] = &[["min", "mitt", "mine"], ["din", "ditt", "dine"], ["sin", "sitt", "sine"], ["vår", "vårt", "våre"]];

/// The agreement a definite noun asks of a possessive after it: `bilen` common, `huset` neuter,
/// `bilene` plural (0, 1, 2 in [`POSSESSIVES`]).
fn definite_form(noun: &str, d: &AffixDict) -> Option<usize> {
    if !noun.chars().all(char::is_lowercase) || !d.check(noun) {
        return None;
    }
    // A lone `-n` or `-t` follows a noun in `-e` (`hagen`, `eplet`); after another letter it is
    // more likely a participle (`kjøpt` of `kjøp`) or a stem's own ending.
    let base = |cut: &[&str]| {
        cut.iter()
            .filter_map(|c| noun.strip_suffix(c).map(|b| (c, b)))
            .find(|(c, b)| (c.len() > 1 || b.ends_with('e')) && d.check(b))
            .map(|(_, b)| b.to_string())
    };
    if let Some(b) = base(&["ene", "ne"]) {
        // `bilene`; `-ene` of a noun the dictionary knows in the singular.
        return gender(&b, d).map(|_| 2);
    }
    if let Some(b) = base(&["et", "t"]) {
        return (gender(&b, d) == Some(Gender::Neuter)).then_some(1);
    }
    if let Some(b) = base(&["en", "n"]) {
        return (gender(&b, d) == Some(Gender::Common)).then_some(0);
    }
    None
}

/// `bilen ditt` → `bilen din`.
fn possessives(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, d: &AffixDict, out: &mut Vec<Issue>) {
    for (k, pair) in ws.windows(2).enumerate() {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(w0), Some(gap), Some(w1)) = (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1)) else { continue };
        if gap != " " {
            continue;
        }
        let Some((person, written)) = POSSESSIVES.iter().find_map(|p| p.iter().position(|f| *f == w1).map(|i| (p, i))) else { continue };
        // The possessive ends the phrase: punctuation or the end after it, or a function word
        // (`bilen din er ny`). Before another word it may belong to that word (`kastet min ball`).
        let after = ws.get(k + 2).and_then(|(s, e)| Some((text.get(*b1..*s)?, text.get(*s..*e)?)));
        if after.is_some_and(|(g, next)| {
            let next = next.to_lowercase();
            horizontal_space(g) && !FUNCTION_WORDS.contains(&next.as_str()) && !CLAUSE_VERBS.contains(&next.as_str())
        }) {
            continue;
        }
        // After an auxiliary `w0` is a participle (`har kastet min`), not a definite noun.
        let before = k.checked_sub(1).and_then(|p| ws.get(p)).and_then(|(s, e)| text.get(*s..*e));
        if before.is_some_and(|b| AUXILIARIES.contains(&b.to_lowercase().as_str())) {
            continue;
        }
        // A past tense that is also a definite form, after a subject (`Han kastet min i søpla`, `Ola
        // kastet min`), is a verb with an object. After anything else (`elsker huset min`) the noun
        // stays, though `huset` is also the past tense of `huse`.
        let b_end = k.checked_sub(1).and_then(|p| ws.get(p)).map_or(0, |(_, e)| *e);
        let subject = before.is_some_and(|b| {
            matches!(
                b.to_lowercase().as_str(),
                "jeg" | "eg" | "du" | "han" | "hun" | "ho" | "vi" | "me" | "dere" | "de" | "dei" | "man" | "den" | "det"
            ) || (b.chars().next().is_some_and(char::is_uppercase) && text.get(b_end..*a0) == Some(" "))
        });
        if subject && w0.to_lowercase().strip_suffix("et").is_some_and(|b| d.check(&format!("{b}e")) && d.check(b)) {
            continue;
        }
        // `Huset min` at the start of a sentence.
        let Some(wanted) = definite_form(&w0.to_lowercase(), d) else { continue };
        if wanted == written {
            continue;
        }
        let Some(fixed) = person.get(wanted) else { continue };
        let message = say(
            v,
            &format!("Eiendomsordet må samsvare med substantivet: «{w0} {fixed}»"),
            &format!("Eigedomsordet må samsvara med substantivet: «{w0} {fixed}»"),
        );
        out.push(issue(*a1, *b1, message, vec![(*fixed).to_string()], lang));
    }
}

/// The agreement checks, in any order (the caller sorts). Off without a dictionary.
pub(super) fn check(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, d: &AffixDict, out: &mut Vec<Issue>) {
    if d.is_empty() {
        return;
    }
    articles(text, ws, v, lang, d, out);
    possessives(text, ws, v, lang, d, out);
    definiteness(text, ws, v, lang, d, out);
    adjective_gender(text, ws, v, lang, d, out);
    quantifier_number(text, ws, v, lang, d, out);
    prenominal_possessives(text, ws, v, lang, d, out);
}
