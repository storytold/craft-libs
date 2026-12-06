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

/// `en hus` → `et hus`.
fn articles(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, d: &AffixDict, out: &mut Vec<Issue>) {
    for pair in ws.windows(2) {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(w0), Some(gap), Some(w1)) = (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1)) else { continue };
        if gap != " " || FUNCTION_WORDS.contains(&w1) || is_present_verb(w1, d) {
            continue;
        }
        let article = w0.to_lowercase();
        let Some(g) = gender(w1, d) else { continue };
        let fixes: &[&str] = match (v, article.as_str(), g) {
            (Variety::Bokmal, "en" | "ei", Gender::Neuter) => &["et"],
            (Variety::Bokmal, "et", Gender::Common) => &["en"],
            (Variety::Nynorsk, "ein" | "ei", Gender::Neuter) => &["eit"],
            // `ein` or `ei`: the definite form doesn't tell masculine from feminine.
            (Variety::Nynorsk, "eit", Gender::Common) => &["ein", "ei"],
            _ => continue,
        };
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
}
