//! Word order in Norwegian: full verb-second checking and indirect-question order need a part of
//! speech tagger this crate doesn't have, so this module covers one narrow, high-confidence slip
//! instead: an auxiliary or modal verb typed twice around its subject pronoun, left behind when a
//! sentence was reworded (`I dag har jeg har vært der` → `I dag har jeg vært der`, `Han sa han
//! skulle han komme` → `Han sa han skulle komme`). A real second use of the same auxiliary right
//! after its subject pronoun (`vil du vil det?`, "do you really want that") doesn't happen in
//! Norwegian, so this needs no further guard to stay quiet.

use super::{Variety, issue, say};
use crate::Issue;
use crate::ProofLang;

/// Finite auxiliary and modal forms (present, past, Bokmål and Nynorsk) that double this way.
/// Infinitives (`være`, `ha`, `bli`) and participles (`vært`, `hatt`, `blitt`) are left out: a
/// subject pronoun doesn't come right after those, so the pattern below can't match them anyway.
const AUXILIARIES: &[&str] = &[
    "er", "var", "har", "hadde", "blir", "ble", "vart", "kan", "kunne", "skal", "skulle", "vil", "ville", "må", "måtte", "bør", "burde", "får",
    "fikk", "fekk",
];

/// Subject pronouns that can stand between the two auxiliaries.
const SUBJECT_PRONOUNS: &[&str] = &["jeg", "eg", "du", "han", "hun", "ho", "den", "det", "vi", "me", "dere", "de", "dei", "man"];

/// The same auxiliary twice around its subject pronoun (`har jeg har`, `skulle han skulle`).
fn doubled_auxiliary(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, out: &mut Vec<Issue>) {
    for t in ws.windows(3) {
        let [(a0, b0), (a1, b1), (a2, b2)] = t else { continue };
        let (Some(w0), Some(g0), Some(w1), Some(g1), Some(w2)) =
            (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1), text.get(*b1..*a2), text.get(*a2..*b2))
        else {
            continue;
        };
        let lower0 = w0.to_lowercase();
        if g0 != " " || g1 != " " || lower0 != w2.to_lowercase() || !AUXILIARIES.contains(&lower0.as_str()) {
            continue;
        }
        if !SUBJECT_PRONOUNS.contains(&w1.to_lowercase().as_str()) {
            continue;
        }
        let message = say(v, &format!("«{w0}» gjentatt: «{w0} {w1}»"), &format!("«{w0}» gjenteke: «{w0} {w1}»"));
        // Delete the gap before the repeat along with it (`har jeg|_har| vært` → `har jeg vært`).
        out.push(issue(*b1, *b2, message, vec![String::new()], lang));
    }
}

/// The word-order checks, in any order (the caller sorts).
pub(super) fn check(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, out: &mut Vec<Issue>) {
    doubled_auxiliary(text, ws, v, lang, out);
}
