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
}
