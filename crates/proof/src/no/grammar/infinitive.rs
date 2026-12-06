//! `å` and `og` in Norwegian: the infinitive marker `å` and the conjunction `og` sound alike in
//! most of the country and are often swapped.
//!
//! - **`og` between two verbs in the same form** after a verb of position (`sitter å leser` →
//!   `sitter og leser`), and **between two names** (`Petra å Petter`).
//! - **`å` before an infinitive** after a verb that takes one (`liker og danse` → `liker å
//!   danse`), an adjective (`lett og lage`), `for` or `uten` (`for og se`). The word after `og`
//!   must look like an infinitive (Bokmål `-e`, Nynorsk `-e` or `-a`, or a short verb such as `gå`,
//!   `se`) and, with a dictionary, be a word: two verbs in the same form (`prøver og feiler`) stay
//!   quiet.
//! - **The infinitive after `å`** (`begynte å leser` → `å lese`, `å tenkte` → `å tenke`), when the
//!   dictionary knows both forms. An adverb between `å` and the verb (`å heller lese`) and the noun
//!   `å` (a stream: `den lille å renner`) stay quiet. Off without a dictionary.
//! - **A missing `å`** after a verb that takes one (`foretrekker lese` → `foretrekker å lese`).
//!   Only when the dictionary shows the next word is a verb: it knows a present tense (`leser`)
//!   and a past tense (`leste`, `danset`, `prøvde`) for it, or it is a common strong verb. A noun
//!   object (`liker kaffe`, `liker hage`, with `hager` but no `haget`) stays quiet, and so do the
//!   verbs that take a bare infinitive (`kan lese`, `ser dem danse`, `lar ham gå`), which are no
//!   trigger. Off without a dictionary.

use super::{FUNCTION_WORDS, PHRASE_ADJECTIVES, Variety, initial_capital, issue, may_start_sentence, say};
use crate::Issue;
use crate::ProofLang;
use crate::affix::AffixDict;

/// Verbs of position followed by `og` and a second verb in the same form (`sitter og leser`).
const POSITIONAL: &[&str] = &[
    "sitter", "satt", "står", "sto", "stod", "ligger", "lå", "går", "gikk", // Bokmål
    "sit", "sat", "ligg", "låg", "gjekk", // Nynorsk
];

/// Adverbs ending in `-er` that may stand between `å` and an infinitive (`å heller lese`).
const ADVERBS_IN_ER: &[&str] = &["heller", "etter", "under", "over", "lenger", "sammen", "nesten", "aller", "ellers", "derfor", "seinare"];

/// `sitter å leser` → `sitter og leser`: `å` marks an infinitive, never a present-tense verb.
fn og_after_position(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, out: &mut Vec<Issue>) {
    for t in ws.windows(3) {
        let [(a0, b0), (a1, b1), (a2, b2)] = t else { continue };
        let (Some(w0), Some(g0), Some(w1), Some(g1), Some(w2)) =
            (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1), text.get(*b1..*a2), text.get(*a2..*b2))
        else {
            continue;
        };
        if g0 != " " || g1 != " " || w1 != "å" || !POSITIONAL.contains(&w0.to_lowercase().as_str()) {
            continue;
        }
        let present = w2.ends_with("er") || (v == Variety::Nynorsk && w2.ends_with("ar"));
        if w2.chars().count() < 4 || !w2.chars().all(char::is_lowercase) || !present || ADVERBS_IN_ER.contains(&w2) {
            continue;
        }
        let message = say(
            v,
            &format!("«og» binder sammen to verb i samme form: «{w0} og {w2}»"),
            &format!("«og» bind saman to verb i same form: «{w0} og {w2}»"),
        );
        out.push(issue(*a1, *b1, message, vec!["og".into()], lang));
    }
}

/// Finite verbs that take `å` and an infinitive (`liker å danse`), present and past, Bokmål and
/// Nynorsk. Words that are also common nouns before `og` (`lærer og elev`, `lover og regler`)
/// are left out.
const TAKES_INFINITIVE: &[&str] = &[
    // Bokmål.
    "liker",
    "likte",
    "prøver",
    "prøvde",
    "begynner",
    "begynte",
    "slutter",
    "sluttet",
    "pleier",
    "pleide",
    "ønsker",
    "ønsket",
    "håper",
    "håpet",
    "glemmer",
    "glemte",
    "husker",
    "husket",
    "elsker",
    "elsket",
    "hater",
    "hatet",
    "orker",
    "orket",
    "gidder",
    "gadd",
    "klarer",
    "klarte",
    "greier",
    "greide",
    "rekker",
    "rakk",
    "nekter",
    "nektet",
    "velger",
    "valgte",
    "forsøker",
    "forsøkte",
    "fortsetter",
    "fortsatte",
    "unngår",
    "unngikk",
    "trenger",
    "trengte",
    "planlegger",
    "planla",
    "bestemmer",
    "bestemte",
    "foretrekker",
    "foretrakk",
    "vurderer",
    "vurderte",
    "våger",
    "våget",
    // Nynorsk.
    "likar",
    "prøvar",
    "byrjar",
    "byrja",
    "sluttar",
    "slutta",
    "pleiar",
    "pleidde",
    "ønskjer",
    "ønskte",
    "håpar",
    "håpa",
    "gløymer",
    "gløymde",
    "hugsar",
    "hugsa",
    "elskar",
    "elska",
    "hatar",
    "hata",
    "orkar",
    "orka",
    "klarar",
    "klara",
    "nektar",
    "nekta",
    "freistar",
    "freista",
    "treng",
    "trong",
    "tenkjer",
];

/// Adjectives after which an infinitive takes `å` (`lett å lage`, `viktig å huske`).
const ADJECTIVES_BEFORE_INFINITIVE: &[&str] = &[
    "lett",
    "lettere",
    "lettare",
    "vanskelig",
    "vanskeleg",
    "gøy",
    "morsomt",
    "moro",
    "kjekt",
    "greit",
    "viktig",
    "viktigere",
    "viktigare",
    "mulig",
    "mogleg",
    "umulig",
    "umogleg",
    "nødvendig",
    "naudsynt",
    "deilig",
    "herlig",
    "vondt",
    "farlig",
    "farleg",
    "dumt",
    "lurt",
    "smart",
    "trygt",
];

/// Short infinitives that don't end in `-e` (`å gå`, `å se`).
const SHORT_INFINITIVES: &[&str] = &[
    "gå", "se", "få", "ha", "bo", "stå", "slå", "dø", "tro", "nå", "sy", "snu", "si", "ta", "bli", "gi", "le", "be", "ro", "spa", "kle", "ri", "flå",
    "så",
];

/// Does `w`, after `og`, look like an infinitive in `v`, and (with a dictionary) is it a word?
fn looks_infinitive(w: &str, v: Variety, d: &AffixDict) -> bool {
    if !w.chars().all(char::is_lowercase) || w.chars().count() < 2 {
        return false;
    }
    let form = SHORT_INFINITIVES.contains(&w)
        || (w.chars().count() >= 3
            && (w.ends_with('e') || (v == Variety::Nynorsk && w.ends_with('a')))
            && !FUNCTION_WORDS.contains(&w)
            && !PHRASE_ADJECTIVES.contains(&w));
    form && (d.is_empty() || d.check(w))
}

/// `liker og danse` → `liker å danse`; `for og se` → `for å se`.
fn aa_before_infinitive(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, d: &AffixDict, out: &mut Vec<Issue>) {
    for t in ws.windows(3) {
        let [(a0, b0), (a1, b1), (a2, b2)] = t else { continue };
        let (Some(w0), Some(g0), Some(w1), Some(g1), Some(w2)) =
            (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1), text.get(*b1..*a2), text.get(*a2..*b2))
        else {
            continue;
        };
        if g0 != " " || g1 != " " || w1 != "og" {
            continue;
        }
        let lower0 = w0.to_lowercase();
        let takes = TAKES_INFINITIVE.contains(&lower0.as_str())
            || ADJECTIVES_BEFORE_INFINITIVE.contains(&lower0.as_str())
            || matches!(lower0.as_str(), "for" | "uten" | "utan");
        if !takes || !looks_infinitive(w2, v, d) {
            continue;
        }
        let message = say(v, &format!("Infinitiv etter «{w0}» tar «å»: «å {w2}»"), &format!("Infinitiv etter «{w0}» tek «å»: «å {w2}»"));
        out.push(issue(*a1, *b1, message, vec!["å".into()], lang));
    }
}

/// Words that may stand between `å` and its infinitive (`å ikke lese`, `å heller vente`), or end
/// like a finite verb without being one.
const BETWEEN_AA_AND_VERB: &[&str] =
    &["sakte", "meget", "aldri", "alltid", "ofte", "gjerne", "straks", "virkelig", "verkeleg", "egentlig", "eigentleg"];

/// Words before the noun `å` (a stream): `en å`, `den lille å`.
const BEFORE_NOUN_AA: &[&str] = &["en", "ei", "ein", "den", "denne", "lille", "vesle", "stille", "liten", "smal", "brei", "bred", "vår", "langs"];

/// The infinitive of a finite form `w` after `å`, when `d` knows both (`leser` → `lese`,
/// `tenkte` → `tenke`, `danset` → `danse`; Nynorsk `snakkar` → `snakka`).
fn infinitive_of(w: &str, v: Variety, d: &AffixDict) -> Option<String> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(stem) = w.strip_suffix('r')
        && (stem.ends_with('e') || (v == Variety::Nynorsk && stem.ends_with('a')))
    {
        candidates.push(stem.to_string());
    }
    for past in ["te", "et", "de"] {
        if let Some(stem) = w.strip_suffix(past)
            && stem.chars().count() >= 2
        {
            candidates.push(format!("{stem}e"));
        }
    }
    candidates.into_iter().find(|c| c != w && d.check(c))
}

/// `begynte å leser` → `å lese`.
fn infinitive_after_aa(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, d: &AffixDict, out: &mut Vec<Issue>) {
    if d.is_empty() {
        return;
    }
    for (k, t) in ws.windows(3).enumerate() {
        let [(a0, b0), (a1, b1), (a2, b2)] = t else { continue };
        let (Some(w0), Some(g0), Some(w1), Some(g1), Some(w2)) =
            (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1), text.get(*b1..*a2), text.get(*a2..*b2))
        else {
            continue;
        };
        let lower0 = w0.to_lowercase();
        // After a verb of position the fix is `og` ([`og_after_position`]).
        if g0 != " " || g1 != " " || w1 != "å" || POSITIONAL.contains(&lower0.as_str()) || BEFORE_NOUN_AA.contains(&lower0.as_str()) {
            continue;
        }
        if w2.chars().count() < 4 || !w2.chars().all(char::is_lowercase) || ADVERBS_IN_ER.contains(&w2) || BETWEEN_AA_AND_VERB.contains(&w2) {
            continue;
        }
        if FUNCTION_WORDS.contains(&w2) || PHRASE_ADJECTIVES.contains(&w2) || !d.check(w2) {
            continue;
        }
        // An infinitive right after it makes `w2` an adverb (`å raskt lese`).
        let next = ws.get(k + 3).and_then(|(s, e)| Some((text.get(*b2..*s)?, text.get(*s..*e)?)));
        if next.is_some_and(|(gap, n)| gap == " " && looks_infinitive(n, v, d)) {
            continue;
        }
        let Some(inf) = infinitive_of(w2, v, d) else { continue };
        let message = say(v, &format!("Etter «å» kommer verbet i infinitiv: «å {inf}»"), &format!("Etter «å» kjem verbet i infinitiv: «å {inf}»"));
        out.push(issue(*a2, *b2, message, vec![inf], lang));
    }
}

/// Common strong verbs, whose past tense isn't built with `-te`, `-de` or `-et` (`skrive`,
/// `skrev`), Bokmål and Nynorsk. Short ones (`gå`, `se`) have no `-e` to test and are left out.
const STRONG_INFINITIVES: &[&str] = &[
    "skrive", "drikke", "synge", "finne", "sitte", "ligge", "komme", "springe", "hjelpe", "bite", "gripe", "rive", "skyte", "flyte", "fryse",
    "bryte", "sove", "vinne", "binde", "spinne", "stjele", "bære", "skjære", "treffe", "falle", "holde", "henge", "gråte", "vite", "drive", "klyve",
    "nyte", "svømme", "sitje", "liggje", "drikka", "synga", "finna", "koma", "hjelpa", "vinna", "falla", "halda",
];

/// Is `w`, not after `å`, an infinitive by what `d` knows: a present tense and a past tense of it,
/// a strong verb whose present tense it knows, or a Nynorsk `a`-verb with its present in `-ar`? A noun ending in `-e` has a plural in `-r`
/// (`hager`) but no past tense, and a bare noun object (`kaffe`) usually neither.
fn is_verb_infinitive(w: &str, v: Variety, d: &AffixDict) -> bool {
    if d.is_empty() || !w.chars().all(char::is_lowercase) || w.chars().count() < 3 || !d.check(w) {
        return false;
    }
    let stem = match v {
        Variety::Bokmal => w.strip_suffix('e'),
        Variety::Nynorsk => w.strip_suffix('e').or_else(|| w.strip_suffix('a')),
    };
    let Some(stem) = stem.filter(|s| s.chars().count() >= 2) else { return false };
    if FUNCTION_WORDS.contains(&w) || PHRASE_ADJECTIVES.contains(&w) {
        return false;
    }
    let present = d.check(&format!("{w}r")) || (v == Variety::Nynorsk && [format!("{stem}ar"), format!("{stem}er")].iter().any(|p| d.check(p)));
    // A Nynorsk `a`-verb's past tense is its infinitive (`snakka`): its present in `-ar`
    // (`snakkar`) is the evidence, which nouns in `-a` don't have (`sofaer`).
    let a_verb = v == Variety::Nynorsk && w.ends_with('a') && d.check(&format!("{w}r"));
    let past = a_verb || STRONG_INFINITIVES.contains(&w) || ["te", "de", "et"].iter().any(|e| d.check(&format!("{stem}{e}")));
    present && past
}

/// `foretrekker lese` → `foretrekker å lese`.
fn missing_aa(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, d: &AffixDict, out: &mut Vec<Issue>) {
    if d.is_empty() {
        return;
    }
    for pair in ws.windows(2) {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(w0), Some(gap), Some(w1)) = (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1)) else { continue };
        if gap != " " || !TAKES_INFINITIVE.contains(&w0.to_lowercase().as_str()) || !is_verb_infinitive(w1, v, d) {
            continue;
        }
        let fixed = format!("å {w1}");
        let message = say(v, &format!("Infinitiv etter «{w0}» tar «å»: «{w0} {fixed}»"), &format!("Infinitiv etter «{w0}» tek «å»: «{w0} {fixed}»"));
        out.push(issue(*a1, *b1, message, vec![fixed], lang));
    }
}

/// `Petra å Petter` → `Petra og Petter`: `å` never stands between two names.
fn og_between_names(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, out: &mut Vec<Issue>) {
    for (k, t) in ws.windows(3).enumerate() {
        let [(a0, b0), (a1, b1), (a2, b2)] = t else { continue };
        let (Some(w0), Some(g0), Some(w1), Some(g1), Some(w2)) =
            (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1), text.get(*b1..*a2), text.get(*a2..*b2))
        else {
            continue;
        };
        if g0 != " " || g1 != " " || w1 != "å" || !initial_capital(w0) || !initial_capital(w2) {
            continue;
        }
        // The first word of a sentence is capitalized anyway (`Prøv å Google det`).
        let gap_before = k.checked_sub(1).and_then(|p| ws.get(p)).and_then(|(_, e)| text.get(*e..*a0));
        if gap_before.is_none_or(may_start_sentence) {
            continue;
        }
        let message = say(v, &format!("«og» binder sammen to navn: «{w0} og {w2}»"), &format!("«og» bind saman to namn: «{w0} og {w2}»"));
        out.push(issue(*a1, *b1, message, vec!["og".into()], lang));
    }
}

/// The `å`/`og` checks, in any order (the caller sorts).
pub(super) fn check(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, d: &AffixDict, out: &mut Vec<Issue>) {
    og_after_position(text, ws, v, lang, out);
    og_between_names(text, ws, v, lang, out);
    aa_before_infinitive(text, ws, v, lang, d, out);
    infinitive_after_aa(text, ws, v, lang, d, out);
    missing_aa(text, ws, v, lang, d, out);
}
