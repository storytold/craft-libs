//! The present, imperfect, conditional and future of French verbs, by the endings the installed
//! dictionary confirms: `finit` is a verb form because `finir` is an entry and `finissent` a word.

use super::context::Lexicon;

/// Who the verb agrees with, as an index into the rows below.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Person {
    First = 0,
    Second = 1,
    Third = 2,
    Plural = 3,
}

/// The endings of `je`, `tu`, `il` and `ils`, the ending of the infinitive when it proves the verb,
/// and more endings that must make words.
struct Paradigm {
    endings: [&'static str; 4],
    infinitive: &'static str,
    proofs: &'static [&'static str],
}

const PARADIGMS: &[Paradigm] = &[
    // manger, finir, attendre, conduire, tenir.
    Paradigm { endings: ["e", "es", "e", "ent"], infinitive: "er", proofs: &["iez"] },
    Paradigm { endings: ["is", "is", "it", "issent"], infinitive: "ir", proofs: &["issent"] },
    Paradigm { endings: ["ds", "ds", "d", "dent"], infinitive: "dre", proofs: &["dent"] },
    Paradigm { endings: ["s", "s", "t", "sent"], infinitive: "re", proofs: &["sent", "t"] },
    Paradigm { endings: ["iens", "iens", "ient", "iennent"], infinitive: "enir", proofs: &["iennent"] },
    // The imperfect and the conditional, then the future, of any verb.
    Paradigm { endings: ["ais", "ais", "ait", "aient"], infinitive: "", proofs: &["ais", "ait", "aient"] },
    Paradigm { endings: ["rai", "ras", "ra", "ront"], infinitive: "", proofs: &["rai", "ras", "ra", "ront"] },
];

/// Irregular verbs, whole forms of `je`, `tu`, `il` and `ils`.
const IRREGULAR: &[[&str; 4]] = &[
    ["ai", "as", "a", "ont"],
    ["suis", "es", "est", "sont"],
    // `suivre`: `tu suis le chemin`.
    ["suis", "suis", "suit", "suivent"],
    ["vais", "vas", "va", "vont"],
    ["fais", "fais", "fait", "font"],
    ["peux", "peux", "peut", "peuvent"],
    ["veux", "veux", "veut", "veulent"],
    ["dois", "dois", "doit", "doivent"],
    ["sais", "sais", "sait", "savent"],
    ["vois", "vois", "voit", "voient"],
    ["crois", "crois", "croit", "croient"],
    ["mets", "mets", "met", "mettent"],
    ["permets", "permets", "permet", "permettent"],
    ["promets", "promets", "promet", "promettent"],
    ["prends", "prends", "prend", "prennent"],
    ["comprends", "comprends", "comprend", "comprennent"],
    ["apprends", "apprends", "apprend", "apprennent"],
    ["pars", "pars", "part", "partent"],
    ["sors", "sors", "sort", "sortent"],
    ["dors", "dors", "dort", "dorment"],
    ["sens", "sens", "sent", "sentent"],
    ["sers", "sers", "sert", "servent"],
    ["écris", "écris", "écrit", "écrivent"],
    ["vis", "vis", "vit", "vivent"],
    ["connais", "connais", "connaît", "connaissent"],
    ["connais", "connais", "connait", "connaissent"],
    ["reçois", "reçois", "reçoit", "reçoivent"],
    ["bois", "bois", "boit", "boivent"],
    ["viens", "viens", "vient", "viennent"],
    ["tiens", "tiens", "tient", "tiennent"],
    ["cours", "cours", "court", "courent"],
    ["ouvre", "ouvres", "ouvre", "ouvrent"],
    ["offre", "offres", "offre", "offrent"],
    ["souffre", "souffres", "souffre", "souffrent"],
    ["couvre", "couvres", "couvre", "couvrent"],
    ["découvre", "découvres", "découvre", "découvrent"],
    ["sois", "sois", "soit", "soient"],
    ["aie", "aies", "ait", "aient"],
    ["fasse", "fasses", "fasse", "fassent"],
    ["aille", "ailles", "aille", "aillent"],
    ["puisse", "puisses", "puisse", "puissent"],
];

/// The form of the verb `word` that agrees with `person`, when `word` can't: `None` when it agrees
/// in some verb and tense, or isn't a known form.
pub(super) fn agree(word: &str, person: Person, lexicon: Option<&Lexicon>) -> Option<String> {
    let mut fix = None;
    for row in IRREGULAR.iter().filter(|row| row.contains(&word)) {
        let right = row.get(person as usize)?;
        if *right == word {
            return None;
        }
        fix.get_or_insert_with(|| (*right).to_string());
    }
    // A form of an irregular verb is not read as a regular one (`sent`, `vit`).
    let Some(lexicon) = lexicon.filter(|_| fix.is_none()) else { return fix };
    // `il pressent`, from `pressentir`, not `presser`.
    if word == "pressent" {
        return None;
    }
    for p in PARADIGMS {
        let right = p.endings.get(person as usize)?;
        for ending in p.endings {
            let Some(root) = word.strip_suffix(ending).filter(|r| r.chars().take(2).count() == 2) else { continue };
            let verb = match p.infinitive {
                "" => true,
                "er" => lexicon.verb_root(root),
                infinitive => lexicon.0.is_entry(&format!("{root}{infinitive}")),
            };
            if !verb || !p.proofs.iter().all(|e| lexicon.0.check(&format!("{root}{e}"))) {
                continue;
            }
            if *right == ending {
                return None;
            }
            let form = format!("{root}{right}");
            if fix.is_none() && lexicon.0.check(&form) {
                fix = Some(form);
            }
        }
    }
    fix
}
