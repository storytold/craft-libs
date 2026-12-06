//! Agreement in Norwegian noun phrases: gender and number between a noun and the words that go
//! with it.
//!
//! The dictionaries record no gender, so a noun's gender is read from the definite form the
//! dictionary knows: common gender takes `-en` (`bilen`, `hagen`), neuter `-et` (`huset`,
//! `eplet`). A noun with both (`rommet`, the room, and `rommen`, the rum) or neither has no gender
//! here, and every rule stays quiet on it. Without a dictionary these rules are off.
//!
//! - **Indefinite article** (`en hus` → `et hus`, `et bil` → `en bil`, `ei eple` → `et eple`;
//!   Nynorsk `ein`/`ei`/`eit`). Bokmål `ei` against a masculine noun, or Nynorsk `ein` against a
//!   feminine one, isn't told: the definite forms don't separate the two. A word that is also a
//!   present-tense verb (`en bor i Oslo`, "one lives in Oslo") stays quiet.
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
//! - **A distributive quantifier agreeing with its noun** (`hver bøker` → `hver bok`, `hvert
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

/// Is `w` also a present-tense verb (`bor` of `bo`, `leser` of `lese`)?
fn is_present_verb(w: &str, d: &AffixDict) -> bool {
    w.strip_suffix('r').is_some_and(|stem| stem.chars().count() >= 2 && d.check(stem))
}

/// Is `w` an indefinite article in `v` (`en`/`ei`/`et`; Nynorsk `ein`/`ei`/`eit`)?
fn is_indefinite_article(w: &str, v: Variety) -> bool {
    matches!((v, w), (Variety::Bokmal, "en" | "ei" | "et") | (Variety::Nynorsk, "ein" | "ei" | "eit"))
}

/// The indefinite article(s) for gender `g` in `v`: one, except Nynorsk common gender, where the
/// definite forms don't separate masculine (`ein`) from feminine (`ei`).
fn indefinite_articles(v: Variety, g: Gender) -> &'static [&'static str] {
    match (v, g) {
        (Variety::Bokmal, Gender::Common) => &["en"],
        (Variety::Bokmal, Gender::Neuter) => &["et"],
        (Variety::Nynorsk, Gender::Common) => &["ein", "ei"],
        (Variety::Nynorsk, Gender::Neuter) => &["eit"],
    }
}

/// `en hus` → `et hus`.
fn articles(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, d: &AffixDict, out: &mut Vec<Issue>) {
    for pair in ws.windows(2) {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(w0), Some(gap), Some(w1)) = (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1)) else { continue };
        if gap != " " || FUNCTION_WORDS.contains(&w1) || is_present_verb(w1, d) {
            continue;
        }
        let article = w0.to_lowercase();
        if !is_indefinite_article(&article, v) {
            continue;
        }
        let Some(g) = gender(w1, d) else { continue };
        let fixes = indefinite_articles(v, g);
        if fixes.contains(&article.as_str()) {
            continue;
        }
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

/// The category 0/1/2 an indefinite noun `w` takes ([`POSSESSIVES`]' and [`QUANTIFIER_PAIRS`]'
/// index), with the gender that decided it (always the noun's own, even for the plural): common
/// singular, neuter singular, or plural, read the same way as [`gender`], but from the noun's own
/// indefinite plural suffix (`-er`, either gender) instead of a definite one. `None` for a noun of
/// both genders, neither, or capitalized ([`gender`] itself refuses those).
fn indefinite_form(w: &str, d: &AffixDict) -> Option<(usize, Gender)> {
    if let Some(base) = w.strip_suffix("er")
        && let Some(g) = gender(base, d)
    {
        return Some((2, g));
    }
    gender(w, d).map(|g| (if g == Gender::Common { 0 } else { 1 }, g))
}

/// Quantifiers with a common and a neuter singular form, both varieties (`hver`/`hvert`,
/// Nynorsk `kvar`/`kvart`). No plural form of their own: a plural noun is always wrong after one.
const QUANTIFIER_PAIRS: &[(&str, &str)] = &[("hver", "hvert")];
const QUANTIFIER_PAIRS_NN: &[(&str, &str)] = &[("kvar", "kvart")];

/// `hvert problemer` → `hvert problem`.
fn quantifier_number(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, d: &AffixDict, out: &mut Vec<Issue>) {
    let pairs: &[(&str, &str)] = if v == Variety::Nynorsk { QUANTIFIER_PAIRS_NN } else { QUANTIFIER_PAIRS };
    for pair in ws.windows(2) {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(w0), Some(gap), Some(w1)) = (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1)) else { continue };
        if gap != " " || FUNCTION_WORDS.contains(&w1) || is_present_verb(w1, d) {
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
        let Some((noun, g)) = indefinite_form(w1, d) else { continue };
        if noun == written {
            continue;
        }
        let correct_quantifier = if g == Gender::Common { q.0 } else { q.1 };
        let correct_noun = if noun == 2 { w1.strip_suffix("er").unwrap_or(w1) } else { w1 };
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
    for pair in ws.windows(2) {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(w0), Some(gap), Some(w1)) = (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1)) else { continue };
        if gap != " " || FUNCTION_WORDS.contains(&w1) || is_present_verb(w1, d) {
            continue;
        }
        let lower0 = w0.to_lowercase();
        let Some((person, written)) = POSSESSIVES.iter().find_map(|p| p.iter().position(|f| *f == lower0).map(|i| (p, i))) else {
            continue;
        };
        let Some((wanted, _)) = indefinite_form(w1, d) else { continue };
        if wanted == written {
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

/// The noun `base` of a definite-form noun `w`: common (`-en`), neuter (`-et`), whichever
/// definite suffix `w` ends in, when `d` knows `base` with that gender. The plural (`-ene`)
/// isn't a case for an indefinite article and isn't judged here.
fn definite_noun(w: &str, d: &AffixDict) -> Option<(String, Gender)> {
    if w.chars().count() < 3 || !w.chars().all(char::is_lowercase) {
        return None;
    }
    if let Some(base) = w.strip_suffix("en")
        && gender(base, d) == Some(Gender::Common)
    {
        return Some((base.to_string(), Gender::Common));
    }
    if let Some(base) = w.strip_suffix("et")
        && gender(base, d) == Some(Gender::Neuter)
    {
        return Some((base.to_string(), Gender::Neuter));
    }
    None
}

/// `et huset` → `et hus`: a definite noun can't follow an indefinite article.
fn definiteness(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, d: &AffixDict, out: &mut Vec<Issue>) {
    for pair in ws.windows(2) {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(w0), Some(gap), Some(w1)) = (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1)) else { continue };
        if gap != " " || !is_indefinite_article(&w0.to_lowercase(), v) {
            continue;
        }
        let Some((base, g)) = definite_noun(w1, d) else { continue };
        let article = same_case(w0, indefinite_articles(v, g).first().unwrap_or(&"en"));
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
    for t in ws.windows(3) {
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
        let correct_adj = if g == Gender::Common { common_form } else { neuter_form };
        let correct_article = same_case(w0, indefinite_articles(v, g).first().unwrap_or(&"en"));
        if w1 == *correct_adj && w0.to_lowercase() == correct_article.to_lowercase() {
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

/// The possessive forms of one person: common singular, neuter singular, plural (`min`, `mitt`,
/// `mine`). The feminine `mi` goes with `-a` nouns (`boka mi`), which aren't judged here.
const POSSESSIVES: &[[&str; 3]] = &[["min", "mitt", "mine"], ["din", "ditt", "dine"], ["sin", "sitt", "sine"], ["vår", "vårt", "våre"]];

/// The agreement a definite noun asks of a possessive after it: `bilen` common, `huset` neuter,
/// `bilene` plural (0, 1, 2 in [`POSSESSIVES`]).
fn definite_form(noun: &str, d: &AffixDict) -> Option<usize> {
    if !noun.chars().all(char::is_lowercase) || !d.check(noun) {
        return None;
    }
    let base = |cut: &[&str]| cut.iter().filter_map(|c| noun.strip_suffix(c)).find(|b| d.check(b)).map(str::to_string);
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
        if after.is_some_and(|(g, next)| g == " " && !FUNCTION_WORDS.contains(&next.to_lowercase().as_str())) {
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
