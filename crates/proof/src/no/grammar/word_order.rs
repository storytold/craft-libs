//! Word order in Norwegian: full verb-second checking and indirect-question order need a part of
//! speech tagger this crate doesn't have, so this module covers one narrow, high-confidence slip
//! instead: an auxiliary or modal verb typed twice around its subject pronoun, left behind when a
//! sentence was reworded (`I dag har jeg har vært der` → `I dag har jeg vært der`, `Da skulle han
//! skulle komme` → `Da skulle han komme`). A real second use of the same auxiliary right
//! after its subject pronoun (`vil du vil det?`, "do you really want that") doesn't happen in
//! Norwegian. A cleft (`hva det er du er redd for`) does keep both, so `er`/`var` right after
//! `det` or `den` stays quiet; other auxiliaries there are still the slip (`det har jeg har gjort`).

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

/// Words of quantity that make a following `får` the noun, "sheep" (`hvor mange får de får`).
const QUANTITY_WORDS: &[&str] =
    &["mange", "få", "noen", "nokre", "flere", "fleire", "alle", "begge", "hvor", "kor", "to", "tre", "fire", "fem", "ti", "hundre"];

/// Subject pronouns that can stand between the two auxiliaries.
const SUBJECT_PRONOUNS: &[&str] = &["jeg", "eg", "du", "han", "hun", "ho", "den", "det", "vi", "me", "dere", "de", "dei", "man"];

/// Adverbs that often open a sentence before its verb (`Endelig er du hjemme`), so a word there
/// is not the noun subject of a clause with `at` left out: a closed list, and the adverb endings
/// `-lig` and `-vis` (`heldigvis`, `vanligvis`), which nouns rarely have.
fn is_fronted_adverb(lower: &str) -> bool {
    const FRONTED: &[&str] = &[
        "kanskje",
        "dessverre",
        "egentlig",
        "fortsatt",
        "allerede",
        "nettopp",
        "derfor",
        "likevel",
        "faktisk",
        "ellers",
        "deretter",
        "etterpå",
        "senere",
        "seinare",
        "igjen",
        "akkurat",
        "snart",
        "endeleg",
        "plutseleg",
    ];
    FRONTED.contains(&lower) || lower.ends_with("lig") || lower.ends_with("vis")
}

/// The same auxiliary twice around its subject pronoun (`har jeg har`, `skulle han skulle`).
fn doubled_auxiliary(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, out: &mut Vec<Issue>) {
    let soms = latest_som(text, ws);
    for (k, t) in ws.windows(3).enumerate() {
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
        // A cleft keeps both (`hva det er du er redd for`): the first verb belongs to `det er`.
        // Only a word in the same clause counts: `Jeg så det. Er du er hjemme?` has a sentence end between.
        let before = k
            .checked_sub(1)
            .and_then(|p| ws.get(p))
            .filter(|(_, e)| text.get(*e..*a0).is_some_and(|gap| gap.chars().all(char::is_whitespace)))
            .and_then(|(s, e)| text.get(*s..*e));
        if matches!(lower0.as_str(), "er" | "var") && before.is_some_and(|b| matches!(b.to_lowercase().as_str(), "det" | "den")) {
            continue;
        }
        // `hvor mange får de får`: after a word of quantity the first `får` is the noun, "sheep".
        if lower0 == "får" && before.is_some_and(|b| QUANTITY_WORDS.contains(&b.to_lowercase().as_str()) || b.chars().all(|c| c.is_ascii_digit())) {
            continue;
        }
        // `Problemet er det er for dyrt`: with `at` left out, a noun before `er`/`var` is the
        // subject of the whole clause, and the second verb is the clause's own.
        if matches!(lower0.as_str(), "er" | "var")
            && before.is_some_and(|b| {
                let lower = b.to_lowercase();
                b.chars().count() > 3
                    && !matches!(lower.as_str(), "hvor" | "hvem" | "hvorfor" | "når" | "ikke" | "alltid" | "aldri" | "ofte" | "også" | "bare")
                    && !is_fronted_adverb(&lower)
            })
        {
            continue;
        }
        // `Folk som har det har det bra`: after `som` the first verb ends a relative clause, and
        // `det` is its object.
        if before
            .is_some_and(|b| b.eq_ignore_ascii_case("som") || (matches!(w1, "det" | "den") && SUBJECT_PRONOUNS.contains(&b.to_lowercase().as_str())))
        {
            continue;
        }
        // `De som til tross for alt har den har fått beskjed`: a relative clause earlier in the
        // sentence, however long, may have its own verb here, with the comma that ends it missing.
        // Only a `som` in the same sentence counts (`Som før. I dag har jeg har vært der` is the slip).
        if k.checked_sub(2).and_then(|p| soms.get(p)).zip(soms.get(k)).is_some_and(|((s0, som), (s1, _))| s0 == s1 && som.is_some()) {
            continue;
        }
        // `Ho skulle ho skulle koma`: the subject is doubled too, so both words go (`Ho skulle
        // koma`); deleting the verb alone would leave `Ho skulle ho koma`.
        if before.is_some_and(|b| b.eq_ignore_ascii_case(w1)) {
            let message = say(v, &format!("«{w1} {w2}» gjentatt"), &format!("«{w1} {w2}» gjenteke"));
            out.push(issue(*b0, *b2, message, vec![String::new()], lang));
            continue;
        }
        let message = say(v, &format!("«{w0}» gjentatt: «{w0} {w1}»"), &format!("«{w0}» gjenteke: «{w0} {w1}»"));
        // Delete the gap before the repeat along with it (`har jeg|_har| vært` → `har jeg vært`).
        out.push(issue(*b1, *b2, message, vec![String::new()], lang));
    }
}

/// For each word in `ws`, the number of its sentence (counting `.`, `!` and `?` between words) and
/// the index of the latest `som` at or before it in that sentence, in one pass over the text.
fn latest_som(text: &str, ws: &[(usize, usize)]) -> Vec<(usize, Option<usize>)> {
    let mut found = Vec::with_capacity(ws.len());
    let (mut sentence, mut som) = (0, None);
    for (j, (s, e)) in ws.iter().enumerate() {
        let ends_sentence =
            j.checked_sub(1).and_then(|p| ws.get(p)).is_some_and(|(_, prev)| text.get(*prev..*s).is_none_or(|gap| gap.contains(['.', '!', '?'])));
        if ends_sentence {
            sentence += 1;
            som = None;
        }
        if text.get(*s..*e).is_some_and(|w| w.eq_ignore_ascii_case("som")) {
            som = Some(j);
        }
        found.push((sentence, som));
    }
    found
}

/// The word-order checks, in any order (the caller sorts).
pub(super) fn check(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, out: &mut Vec<Issue>) {
    doubled_auxiliary(text, ws, v, lang, out);
}
