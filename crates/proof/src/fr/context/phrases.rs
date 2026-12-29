//! Rules that read further than the word before: a verb past the pronouns between it and its
//! subject (`la voisine l'avais`), a participle after a relative (`les fleurs que tu as acheté`),
//! the moods `il faut que` and `si` ask for, inversions (`peut tu`), and `ne … pas`.

use super::{ADVERBS, BARE_PARTICIPLES, CLITICS, Checker, Lexicon, MODALS, NOT_A_NOUN, PLURAL, SUBJECTS};
use crate::fr::gender::{self, Gender};
use crate::fr::verbs::{Person, agree};

/// Nouns that are also the root of a verb, and its form after `je`, `il` and `on`.
const NOUN_FOR_VERB: &[(&str, &str)] = &[
    ("accueil", "accueille"),
    ("appel", "appelle"),
    ("conseil", "conseille"),
    ("cri", "crie"),
    ("emploi", "emploie"),
    ("ennui", "ennuie"),
    ("envoi", "envoie"),
    ("essai", "essaie"),
    ("oubli", "oublie"),
    ("pari", "parie"),
    ("rappel", "rappelle"),
    ("remerci", "remercie"),
    ("renvoi", "renvoie"),
    ("réveil", "réveille"),
    ("souci", "soucie"),
    ("travail", "travaille"),
];

/// Forms in `-ais` of `je` and `tu`; those of verbs in `-er` come from the dictionary.
const FIRST_IMPERFECT: &[&str] = &[
    "allais",
    "aurais",
    "avais",
    "buvais",
    "connaissais",
    "croyais",
    "devais",
    "devrais",
    "disais",
    "dormais",
    "étais",
    "faisais",
    "ferais",
    "finissais",
    "irais",
    "lisais",
    "mettais",
    "partais",
    "pourrais",
    "pouvais",
    "prenais",
    "savais",
    "serais",
    "sortais",
    "tenais",
    "venais",
    "viendrais",
    "voudrais",
    "voulais",
    "voyais",
    "valais",
    "vaudrais",
    "courais",
    "vivais",
    "suivais",
    "écrivais",
    "riais",
    "perdais",
    "attendais",
    "entendais",
    "répondais",
    "rendais",
    "vendais",
    "battais",
    "conduisais",
    "sentais",
    "ouvrais",
    "offrais",
    "servais",
    "recevais",
    "fallais",
    "faudrais",
];

/// Forms of `nous` in the future, which sound like those of `ils`.
const OUR_FUTURE: &[&str] =
    &["aurons", "devrons", "ferons", "irons", "pourrons", "prendrons", "recevrons", "saurons", "serons", "viendrons", "verrons", "voudrons"];

/// Indicative after `que`, and the subjunctive of `je`, `tu`, `il`, `ils`.
pub(super) const SUBJUNCTIVE: &[(&[&str], [&str; 4])] = &[
    (&["ai", "as", "a", "ont"], ["aie", "aies", "ait", "aient"]),
    (&["suis", "es", "est", "sont", "soi", "soie"], ["sois", "sois", "soit", "soient"]),
    (&["vais", "vas", "va", "vont"], ["aille", "ailles", "aille", "aillent"]),
    (&["fais", "fait", "font"], ["fasse", "fasses", "fasse", "fassent"]),
    (&["peux", "peut", "peuvent"], ["puisse", "puisses", "puisse", "puissent"]),
    (&["sais", "sait", "savent"], ["sache", "saches", "sache", "sachent"]),
    (&["prends", "prend", "prennent"], ["prenne", "prennes", "prenne", "prennent"]),
    (&["apprends", "apprend"], ["apprenne", "apprennes", "apprenne", "apprennent"]),
    (&["comprends", "comprend"], ["comprenne", "comprennes", "comprenne", "comprennent"]),
    (&["viens", "vient"], ["vienne", "viennes", "vienne", "viennent"]),
    (&["reviens", "revient"], ["revienne", "reviennes", "revienne", "reviennent"]),
    (&["tiens", "tient"], ["tienne", "tiennes", "tienne", "tiennent"]),
    (&["finis", "finit", "fini"], ["finisse", "finisses", "finisse", "finissent"]),
    (&["dois", "doit"], ["doive", "doives", "doive", "doivent"]),
    (&["mets", "met"], ["mette", "mettes", "mette", "mettent"]),
    (&["dis", "dit"], ["dise", "dises", "dise", "disent"]),
    (&["pars", "part"], ["parte", "partes", "parte", "partent"]),
    (&["sors", "sort"], ["sorte", "sortes", "sorte", "sortent"]),
    (&["écris", "écrit"], ["écrive", "écrives", "écrive", "écrivent"]),
    (&["lis", "lit"], ["lise", "lises", "lise", "lisent"]),
    (&["réponds", "répond"], ["réponde", "répondes", "réponde", "répondent"]),
    (&["attends", "attend"], ["attende", "attendes", "attende", "attendent"]),
    (&["rends", "rend"], ["rende", "rendes", "rende", "rendent"]),
    (&["perds", "perd"], ["perde", "perdes", "perde", "perdent"]),
    (&["vois", "voit"], ["voie", "voies", "voie", "voient"]),
    (&["reçois", "reçoit"], ["reçoive", "reçoives", "reçoive", "reçoivent"]),
    (&["dors", "dort"], ["dorme", "dormes", "dorme", "dorment"]),
];

/// `peut tu`: what the verb becomes before `-tu`.
const BEFORE_TU: &[(&str, &str)] = &[
    ("peut", "peux"),
    ("peux", "peux"),
    ("veut", "veux"),
    ("veux", "veux"),
    ("sait", "sais"),
    ("sais", "sais"),
    ("va", "vas"),
    ("vas", "vas"),
    ("a", "as"),
    ("as", "as"),
    ("est", "es"),
    ("es", "es"),
    ("doit", "dois"),
    ("dois", "dois"),
    ("fait", "fais"),
    ("fais", "fais"),
    ("vient", "viens"),
    ("viens", "viens"),
    ("connait", "connais"),
    ("connais", "connais"),
    ("pense", "penses"),
    ("penses", "penses"),
    ("pourrait", "pourrais"),
    ("pourrais", "pourrais"),
];

const BEFORE_VOUS: &[&str] = &["pouvez", "voulez", "avez", "êtes", "savez", "allez", "connaissez", "pourriez", "voudriez"];

/// Things that are counted: after `beaucoup de` they are several.
const COUNTED: &[&str] = &[
    "chaise",
    "ami",
    "amie",
    "année",
    "arbre",
    "article",
    "cadeau",
    "chanson",
    "chose",
    "client",
    "collègue",
    "conseil",
    "copain",
    "devoir",
    "document",
    "effort",
    "élève",
    "enfant",
    "erreur",
    "étudiant",
    "exemple",
    "faute",
    "femme",
    "fille",
    "film",
    "fleur",
    "fruit",
    "garçon",
    "heure",
    "homme",
    "idée",
    "image",
    "jeu",
    "jour",
    "légume",
    "livre",
    "magasin",
    "maison",
    "message",
    "minute",
    "mot",
    "personne",
    "photo",
    "problème",
    "produit",
    "projet",
    "question",
    "semaine",
    "souvenir",
    "touriste",
    "vêtement",
    "vidéo",
    "ville",
    "visiteur",
    "voiture",
    "voyage",
];

/// Verbs that take a noun and an infinitive (`regarder les enfants jouer`).
const PERCEPTION: &[&str] = &[
    "vit", "vis", "vir", "observ", "voi", "voy", "vu", "regard", "écout", "entend", "laiss", "fai", "fer", "sent", "envo", "emmen", "aid", "invit",
    "men",
];

/// Roots of verbs that take a person as their object: `ils nous ont invités`.
const OF_PEOPLE: &[&str] = &["accompagn", "aid", "appel", "félicit", "insult", "invit", "oubli", "quitt", "rassur", "remerci", "sauv", "touch"];

/// Verbs of wishing before an infinitive and its pronoun (`je souhaiterais vous rencontrer`).
const WISHES: &[&str] =
    &["souhaite", "souhaiterais", "souhaiterait", "souhaitons", "aimerais", "aimerait", "aimerions", "espère", "espérons", "désire"];

const NE: &[&str] = &["ne", "n"];

/// Starts of the verbs with a mute `h` (`il n’habite pas`); the others keep `ne` (`je ne hais pas`).
const MUTE_H: &[&str] = &["habill", "habit", "héberg", "hérit", "hésit", "honor", "humili", "hydrat", "hypnotis", "hypoth"];

/// Imperfects of `nous` and `vous` that no present looks like (`nous oublions` is a present).
const PAST_WE: &[&str] = &[
    "étions", "avions", "pouvions", "voulions", "devions", "savions", "faisions", "allions", "venions", "étiez", "aviez", "pouviez", "vouliez",
    "deviez", "saviez", "faisiez", "alliez", "veniez",
];
/// Presents that end like an imperfect.
const PRESENT_LIKE_PAST: &[&str] = &[
    "vais",
    "sais",
    "fais",
    "hais",
    "tais",
    "nais",
    "plais",
    "connais",
    "reconnais",
    "parais",
    "disparais",
    "apparais",
    "refais",
    "défais",
    "satisfais",
    "sait",
    "fait",
    "hait",
    "tait",
    "plait",
    "connait",
    "reconnait",
    "parait",
    "disparait",
    "apparait",
    "refait",
    "défait",
    "satisfait",
    "ait",
    "aient",
    "paient",
    "essaient",
    "effraient",
    "balaient",
    "égaient",
];

/// Is `verb` surely in the imperfect?
fn imperfect(verb: &str) -> bool {
    PAST_WE.contains(&verb) || (["ais", "ait", "aient"].iter().any(|e| verb.ends_with(e)) && !PRESENT_LIKE_PAST.contains(&verb))
}

/// Does `ne` lose its vowel before `verb`, or before the pronoun `y`?
fn ne_elides(verb: &str) -> bool {
    super::super::grammar::takes_elision(verb) || MUTE_H.iter().any(|stem| verb.starts_with(stem))
}

impl Checker<'_> {
    pub(super) fn phrases(&mut self, i: usize, lex: &Lexicon, dictionary: bool) {
        let Some(t) = self.at(i) else { return };
        let (word, plain, t_joined) = (t.lower.clone(), t.plain(), t.joined);
        let word = word.as_str();
        // `A très bientôt`; `A est plus grand que B` is about a letter.
        if self.at(i).is_some_and(|t| t.text == "A") && self.starts_sentence(i) {
            let french = self.next(i).is_some_and(|n| {
                lex.0.check(&n.lower) && !n.is(&["est", "et", "ou", "a", "vaut", "ne", "n", "t", "i", "of", "the", "part"])
                    || n.is(&["l", "la", "le", "part"])
            });
            if french {
                self.mark(i, i, "Préposition", &["À"]);
            }
        }
        if self.subject(i) {
            self.mood(i, word);
            self.missing_ne(i);
        }
        self.inversion(i, word);
        self.hyphens(i, word, lex);
        self.usual(i, word, lex, dictionary);
        if !plain {
            return;
        }
        // These need to tell a noun from a verb.
        if dictionary {
            self.far_subject(i, word, lex);
            self.past_participle(i, word, lex);
            self.object_after(i, word, lex);
            self.arrived(i, word, lex);
            self.infinitive_or_not(i, word, lex);
        }
        match word {
            // `un problème don il faut parler`.
            "don"
                if self.before(i).is_some()
                    && self.next_is(i, &["je", "j", "tu", "il", "elle", "on", "nous", "vous", "ils", "elles"])
                    && !self.next_is(i + 1, &["y"]) =>
            {
                self.mark(i, i, "Homophones « don » et « dont »", &["dont"]);
            }
            // `la plupart des élèves non pas compris`.
            "non"
                if self.next_is(i, &["pas"])
                    && self.before(i).is_some_and(|n| lex.singular(&n.lower).is_some() || n.is(&["ils", "elles", "gens"]))
                    && self.at(i + 2).is_some_and(|p| p.follows && participle(&p.lower, lex)) =>
            {
                self.mark(i, i, "Négation et verbe « avoir »", &["n’ont"]);
            }
            // `ce film m'a beaucoup plus`.
            "plus" => {
                let mut k = i;
                while k > 0 && self.before(k).is_some_and(|b| b.is(&["beaucoup", "vraiment", "bien", "énormément", "tellement", "pas", "tout"])) {
                    k -= 1;
                }
                let pleased = k >= 2 && self.before_is(k, &["a", "ont", "avait"]) && self.before_is(k - 1, &["m", "t", "lui", "nous", "vous"]);
                if pleased && k < i && self.next(i).is_none() {
                    self.mark(i, i, "Participe passé de « plaire »", &["plu"]);
                }
            }
            // `ils faisait froid`.
            "faisaient" | "faisait" | "fait" | "fera" | "font" if self.before_is(i, &["ils"]) => {
                if self.next_is(i, &["froid", "beau", "chaud", "nuit", "jour", "noir"]) {
                    let fix = match word {
                        "font" => "il fait".to_string(),
                        "faisaient" => "il faisait".to_string(),
                        w => format!("il {w}"),
                    };
                    self.mark(i - 1, i, "Sujet impersonnel", &[&fix]);
                }
            }
            // `la semaine passé`.
            "passé" | "prochain" | "dernier"
                if self.before_is(i, &["semaine", "année", "nuit", "saison"])
                    && self.before(i - 1).is_some_and(|d| d.is(&["la", "une", "l", "cette"])) =>
            {
                let fix = match word {
                    "passé" => "passée",
                    "prochain" => "prochaine",
                    _ => "dernière",
                };
                self.mark(i, i, "Accord de l’adjectif", &[fix]);
            }
            // `les photos de noël`; `un noël`, `des noëls` are songs.
            "noël" if self.before_is(i, &["de", "à", "pour", "joyeux", "père", "avant", "après", "depuis"]) => {
                self.mark(i, i, "Majuscule d’une fête", &["Noël"]);
            }
            // `une bonne nouvel`.
            "nouvel"
                if self.before(i).is_some()
                    && self.next(i).is_none_or(|n| {
                        gender::of(&n.lower, lex) == Some(Gender::Feminine) && !n.lower.starts_with(['a', 'e', 'i', 'o', 'u', 'é'])
                    }) =>
            {
                self.mark(i, i, "Nom féminin", &["nouvelle"])
            }
            // `on vend la voiture par ce qu'elle consomme`; `surpris par ce qu'il dit` is right.
            "par" if self.next_is(i, &["ce"]) && self.next_is(i + 1, &["que", "qu"]) && self.next(i + 2).is_some_and(|n| n.is(SUBJECTS)) => {
                let passive = self.before(i).is_some_and(|b| {
                    ["é", "ée", "és", "ées", "i", "is", "ise", "t", "te", "u", "ue", "us", "commencer"].iter().any(|e| b.lower.ends_with(e))
                });
                if self.before(i).is_some() && !passive {
                    self.mark(i, i + 1, "Conjonction « parce que »", &["parce"]);
                }
            }
            // `il adore sa`: a possessive has its noun after it.
            "sa" if self.before(i).is_some()
                && self.at(i + 1).is_none_or(|n| {
                    !n.follows && !self.text.get(..n.start).is_some_and(|t| t.trim_end().ends_with(['«', '“', '"', '(', '-', '\'']))
                }) =>
            {
                self.mark(i, i, "Homophones « sa » et « ça »", &["ça"]);
            }
            // `a coté de chez moi`.
            "coté" | "côté" | "cote"
                if self.before_is(i, &["a", "à"]) && (self.next_is(i, &["de", "du", "des", "d"]) || word == "coté" && self.next(i).is_none()) =>
            {
                if word != "côté" || self.before_is(i, &["a"]) {
                    self.mark(i - 1, i, "Locution", &["à côté"]);
                }
            }
            // `d'autre informations`.
            "autre" if t_joined && self.before_is(i, &["d"]) && self.next(i).is_some_and(|n| lex.singular(&n.lower).is_some()) => {
                self.mark(i, i, "Accord", &["autres"]);
            }
            // `merci pour tous`.
            "tous" if self.before_is(i, &["pour"]) && self.next(i).is_none() && self.before(i - 1).is_some_and(|m| m.lower == "merci") => {
                self.mark(i, i, "Pronom « tout »", &["tout"]);
            }
            // `vous trouverai`, `nous serai`: the future of `je`.
            _ if self.before_is(i, &["vous", "nous"])
                && word.ends_with("rai")
                && !self.back(i).take(4).any(|(_, t)| t.is(&["je", "j", "qui"]))
                && word.strip_suffix("ai").is_some_and(|r| lex.0.check(&format!("{r}ez")))
                && !matches!(word, "vrai") =>
            {
                let we = self.before_is(i, &["nous"]);
                let fix = format!("{}{}", word.strip_suffix("ai").unwrap_or(word), if we { "ons" } else { "ez" });
                self.mark(i, i, "Accord du verbe avec son sujet", &[&fix]);
            }
            // `le plutôt possible`.
            "plutôt" if self.before_is(i, &["le", "au"]) && (self.next_is(i, &["possible"]) || self.before_is(i, &["au"])) => {
                self.mark(i, i, "Homophones « plutôt » et « plus tôt »", &["plus tôt"]);
            }
            _ => {}
        }
        self.auxiliaries(i, word, lex);
        self.small_slips(i, word, lex);
        self.infinitives(i, word, lex);
        self.clauses(i, word, lex);
    }

    /// Pronouns and auxiliaries written for one another.
    fn auxiliaries(&mut self, i: usize, word: &str, lex: &Lexicon) {
        match word {
            // `quand à moi`.
            "quand" if self.next_is(i, &["à", "a"]) && self.next_is(i + 1, &["moi", "toi", "lui", "elle", "nous", "vous", "eux", "elles"]) => {
                self.mark(i, i + 1, "Locution « quant à »", &["quant à"]);
            }
            // `deux, voir même trois`.
            "voir"
                if self.next_is(i, &["même"])
                    && !self
                        .before(i)
                        .is_some_and(|b| b.is(&["pour", "de", "à", "sans", "le", "la", "les", "y", "l", "nous", "vous"]) || b.is(MODALS)) =>
            {
                self.mark(i, i, "Homophones « voir » et « voire »", &["voire"]);
            }
            // `je ne c'est pas`.
            "c" if self.before_is(i, &["ne"]) && self.before_is(i - 1, &["je"]) && self.next_is(i, &["est"]) => {
                self.mark(i, i + 1, "Verbe « savoir »", &["sais"]);
            }
            // `il ces trompé`, `elle c'est levée`.
            "ces" | "ses"
                if self.before_is(i, &["il", "elle", "on"])
                    && self.subject(i - 1)
                    && self.next(i).is_some_and(|v| participle(&v.lower, lex) || lex.root(&v.lower, &["ée"]).is_some()) =>
            {
                self.mark(i, i, "Pronom et verbe « être »", &["s’est"]);
            }
            // `je les vu hier`, `tu la mangé`.
            "les" | "la"
                if self.before_is(i, &["je", "tu", "on", "il", "elle"])
                    && self.subject(i - 1)
                    && self.next(i).is_some_and(|v| {
                        v.plain()
                            && participle(&v.lower, lex)
                            && !matches!(v.lower.as_str(), "dit" | "fait" | "finit" | "écrit")
                            // `je les pris dans mes bras`: the past historic.
                            && !(v.lower.ends_with("is") && self.before_is(i, &["je", "tu"]))
                    }) =>
            {
                let fix = if self.before_is(i, &["je"]) {
                    "l’ai"
                } else if self.before_is(i, &["tu"]) {
                    "l’as"
                } else {
                    "l’a"
                };
                self.mark(i, i, "Pronom et verbe « avoir »", &[fix]);
            }
            // `ils l'on dit`.
            "on" if self.at(i).is_some_and(|t| t.joined) && self.before_is(i, &["l"]) && self.before_is(i - 1, &["ils", "elles"]) => {
                self.mark(i, i, "Verbe « avoir »", &["ont"]);
            }
            // `il m'a dis`, `on avait rit`.
            "dis" | "fais" | "rit" | "ris" | "sourit" | "écris" | "suivit" | "servit" | "souffre" | "ouvre" | "met"
                if self.behind_auxiliary(i) && self.at(i - 1).is_some_and(|a| a.lower != "as" || !self.before_is(i - 1, &["les"])) =>
            {
                let fix = match word {
                    "dis" => "dit",
                    "fais" => "fait",
                    "rit" | "ris" => "ri",
                    "sourit" => "souri",
                    "écris" => "écrit",
                    "suivit" => "suivi",
                    "servit" => "servi",
                    "souffre" => "souffert",
                    "ouvre" => "ouvert",
                    _ => "mis",
                };
                self.mark(i, i, "Participe passé après « avoir »", &[fix]);
            }
            // `un nouveau appartement`.
            "nouveau" | "beau" | "vieux" | "ce" if !self.before_is(i, &["tout"]) => {
                let vowel = self.next(i).is_some_and(|n| {
                    n.plain()
                        && n.lower.starts_with(['a', 'e', 'i', 'o', 'u', 'é', 'è', 'ê'])
                        && !n.lower.ends_with(['s', 'x'])
                        && gender::of(&n.lower, lex) == Some(Gender::Masculine)
                });
                if vowel && (word == "ce" || self.before_is(i, &["un", "le", "ce", "mon", "ton", "son", "du", "au", "notre", "votre", "leur"])) {
                    let fix = match word {
                        "nouveau" => "nouvel",
                        "beau" => "bel",
                        "vieux" => "vieil",
                        _ => "cet",
                    };
                    self.mark(i, i, "Forme devant une voyelle", &[fix]);
                }
            }
            _ => {}
        }
    }

    /// Words that are nearly the right one.
    fn small_slips(&mut self, i: usize, word: &str, lex: &Lexicon) {
        match word {
            // `deux cent marches`; `deux cent dix marches` is right.
            "cent"
                if self.before_is(i, &["deux", "trois", "quatre", "cinq", "six", "sept", "huit", "neuf"])
                    && self.next(i).is_some_and(|n| lex.singular(&n.lower).is_some()) =>
            {
                self.mark(i, i, "Accord de « cent »", &["cents"]);
            }
            "pallier"
                if self.before_is(i, &["le", "un", "du", "au", "premier"])
                    || (self.before_is(i, &["de"]) && self.before_is(i - 1, &["voisin", "voisins", "voisine", "voisines"])) =>
            {
                self.mark(i, i, "Nom « palier »", &["palier"]);
            }
            "le" | "bon" | "leur" if self.next_is(i, &["morale"]) => self.mark(i + 1, i + 1, "Homophones « moral » et « morale »", &["moral"]),
            "le" | "les" if self.next_is(i, &["bienvenue"]) => {
                self.mark(i + 1, i + 1, "Accord", &[if word == "le" { "bienvenu" } else { "bienvenus" }]);
            }
            // `embrasse-les de ma par`, `d'autre par`.
            "par"
                if self.before_is(i, &["ma", "ta", "sa", "votre", "notre", "quelque", "nulle"])
                    && !self.next(i).is_some_and(|n| n.plain() && n.lower != "et") =>
            {
                self.mark(i, i, "Homophones « par » et « part »", &["part"]);
            }
            // `j'ai pris pleins de photos`; `des sacs pleins de sable` is right.
            "pleins"
                if self.next_is(i, &["de", "d"])
                    && self.before(i).is_some_and(|b| participle(&b.lower, lex) || b.is(&["ai", "as", "a", "avons", "avez", "ont"])) =>
            {
                self.mark(i, i, "Adverbe invariable", &["plein"]);
            }
            // `je me sens fatiguer`.
            _ if self.before_is(i, &["sens", "sent", "sentais", "sentait"])
                && self.before(i - 1).is_some_and(|c| c.is(&["me", "te", "se"]))
                && lex.root(word, &["er"]).is_some_and(|r| {
                    matches!(
                        r,
                        "fatigu"
                            | "concern"
                            | "oblig"
                            | "soulag"
                            | "gên"
                            | "rassur"
                            | "isol"
                            | "frustr"
                            | "épuis"
                            | "abandonn"
                            | "stress"
                            | "énerv"
                            | "vis"
                            | "bless"
                            | "trahi"
                            | "débord"
                    )
                }) =>
            {
                let fix = format!("{}é", word.strip_suffix("er").unwrap_or(word));
                self.mark(i, i, "Participe passé attendu", &[&fix]);
            }
            _ => {}
        }
    }

    /// Infinitives, participles and orders that sound alike.
    fn infinitives(&mut self, i: usize, word: &str, lex: &Lexicon) {
        match word {
            // `quatre marches à monté`: no noun or participle follows a bare `à`.
            _ if self.before_is(i, &["à"]) && !lex.0.is_entry(word) && lex.root(word, &["é"]).is_some() && self.before(i - 1).is_some() => {
                // `le parti à dénoncé la loi`: the clause has no verb yet, so `à` stands for `a`.
                if self.before_is(i - 1, &["qui"]) || self.lacks_a_verb(i - 1, lex) {
                    self.mark(i - 1, i - 1, "Verbe « avoir »", &["a"]);
                    return;
                }
                let fix = format!("{}er", word.strip_suffix('é').unwrap_or(word));
                self.mark(i, i, "Infinitif attendu", &[&fix]);
            }
            // `ils vont baissées`.
            _ if self.before(i).is_some_and(|m| m.is(MODALS))
                // `il les veut engagées`.
                && !self.before_is(i - 1, &["la", "les", "l"])
                && !lex.0.is_entry(word)
                && lex.root(word, &["ée", "és", "ées"]).is_some_and(|r| gender::of(&format!("{r}ée"), lex).is_none()) =>
            {
                let fix = format!("{}er", lex.root(word, &["ée", "és", "ées"]).unwrap_or(word));
                self.mark(i, i, "Infinitif attendu", &[&fix]);
            }
            // `si vous allez là-bas, réservé à l'avance`.
            _ if !self.at(i).is_some_and(|t| t.follows)
                && i > 0
                && lex.root(word, &["é"]).is_some()
                && self.at(i).and_then(|t| self.text.get(..t.start)).is_some_and(|b| b.trim_end().ends_with(','))
                && self.next(i).is_some_and(|n| n.is(&["à", "le", "la", "les", "l", "un", "une", "des", "votre", "vos", "bien", "en", "nous"]))
                && self.back(i).take(24).any(|(n, t)| t.is(&["si", "quand", "lorsque"]) && self.next_is(n, &["vous"]))
                && !self.back(i).take(12).any(|(_, t)| t.is(&["pour", "devez", "pouvez", "voulez", "de"])) =>
            {
                let fix = format!("{}ez", lex.root(word, &["é"]).unwrap_or(word));
                self.mark(i, i, "Impératif attendu", &[&fix]);
            }
            // `je vous pris d'agréer`.
            "pris" | "prit" if self.before_is(i, &["vous", "te"]) && self.before_is(i - 1, &["je"]) && self.next_is(i, &["de", "d"]) => {
                self.mark(i, i, "Verbe « prier »", &["prie"]);
            }
            // `je ni crois pas`.
            "ni" if self.before_is(i, &["je", "tu", "il", "elle", "on", "nous", "vous", "ils", "elles"])
                && self.subject(i.saturating_sub(1))
                && self.next(i).is_some_and(|v| !v.is(SUBJECTS)) =>
            {
                self.mark(i, i, "Homophones « ni » et « n’y »", &["n’y"]);
            }
            // `doivent êtres envoyés`.
            "êtres"
                if self.before(i).is_some_and(|m| m.is(MODALS) || m.is(&["peuvent", "pas", "pour", "de"]))
                    && self.next(i).is_some_and(|n| lex.root(&n.lower, &["é", "er", "és", "ée", "ées"]).is_some()) =>
            {
                self.mark(i, i, "Verbe « être »", &["être"]);
            }
            "cuir" if self.before_is(i, &["laissez", "laisser", "laisse", "faire", "faites", "fais", "fait"]) => {
                self.mark(i, i, "Infinitif attendu", &["cuire"])
            }
            // `il a laissé passé trois buts`.
            _ if self.before_is(i, &["laissé", "laisser", "laisse", "laissez", "faire", "faites"])
                && lex.root(word, &["é"]).is_some_and(|r| {
                    matches!(r, "pass" | "tomb" | "entr" | "all" | "rentr" | "mont" | "travers" | "repos" | "refroid" | "chauff")
                }) =>
            {
                let fix = format!("{}er", word.strip_suffix('é').unwrap_or(word));
                self.mark(i, i, "Infinitif attendu", &[&fix]);
            }
            // `ils ont tout rénover`.
            _ if self.before_is(i, &["tout"])
                && self.behind_auxiliary(i - 1)
                && lex.root(word, &["er"]).is_some()
                && gender::of(word, lex).is_none() =>
            {
                let fix = format!("{}é", word.strip_suffix("er").unwrap_or(word));
                self.mark(i, i, "Participe passé après « avoir »", &[&fix]);
            }
            _ => {}
        }
    }

    /// Whether the sentence up to the `à` at `i` is only a noun phrase that a verb must follow.
    fn lacks_a_verb(&self, i: usize, lex: &Lexicon) -> bool {
        let mut first = i;
        for (k, t) in self.back(i).take(14) {
            first = k;
            // `le parti`, `la commande`: a noun, for its article.
            if self.before_is(k, &["le", "la", "l", "un", "une", "ce", "cette", "cet", "mon", "ma", "son", "sa", "notre", "votre", "du", "au"]) {
                continue;
            }
            // A verb, a pronoun or a clause word: the infinitive may be right (`j'ai une lettre à posté`).
            let verb = t.is(SUBJECTS)
                || t.is(MODALS)
                || t.is(ADVERBS)
                || t.is(&[
                    "est",
                    "sont",
                    "a",
                    "ont",
                    "ai",
                    "as",
                    "était",
                    "avait",
                    "il",
                    "y",
                    "que",
                    "qu",
                    "qui",
                    "voici",
                    "voilà",
                    "avec",
                    "pour",
                    "sans",
                    "fait",
                    "reste",
                    "prêt",
                    "prête",
                    "facile",
                    "difficile",
                    "bon",
                    "bonne",
                    "machine",
                    "salle",
                    "fer",
                    "encore",
                    "et",
                ])
                || ["er", "ez", "ait", "aient", "ons"].iter().any(|e| lex.root(&t.lower, &[e]).is_some())
                || participle(&t.lower, lex);
            if verb {
                return false;
            }
        }
        i - first >= 2
            && self.at(first).is_some_and(|t| t.is(&["le", "la", "l", "un", "une", "ce", "cette", "cet", "mon", "ma", "son", "sa", "notre", "votre"]))
            && self.next(i + 1).is_some_and(|n| n.follows)
    }

    /// Verbs whose subject is far, and what is left.
    fn clauses(&mut self, i: usize, word: &str, lex: &Lexicon) {
        match word {
            // `elle rentre triste et ne veux plus`, `rien n'as changé`.
            "veux" | "peux" | "vais" | "dois" | "sais" | "ai" | "as" | "vas"
                if self.before_is(i, NE)
                    && !self.before(i - 1).is_some_and(|b| b.is(SUBJECTS) || b.lower == "ce")
                    && !self.back(i).take(14).any(|(_, t)| t.is(&["je", "j", "tu", "moi", "toi", "qui"])) =>
            {
                if self.before(i - 1).is_some()
                    && let Some(fix) = agree(word, Person::Third, None)
                {
                    self.mark(i, i, "Accord du verbe avec son sujet", &[&fix]);
                }
            }
            // `si tout ce passe bien`.
            "ce" if self.before_is(i, &["tout"]) && self.next_is(i, &["passe", "passait", "passera", "déroule"]) => {
                self.mark(i, i, "Homophones « ce » et « se »", &["se"]);
            }
            // `en attendant, prend soin de toi`.
            "prend"
                if !self.at(i).is_some_and(|t| t.follows)
                    && i > 0
                    && (self.next_is(i, &["soin", "ton", "ta", "tes"])
                        // `En 1485, prend le titre de duc` has lost its subject.
                        || self.next_is(i, &["le"]) && self.near(i).any(|(_, t)| t.is(&["tu", "te", "t", "toi", "ton", "ta", "tes"]))) =>
            {
                self.mark(i, i, "Impératif", &["prends"]);
            }
            // `de plus en plus polluer`.
            _ if self.before_is(i, &["plus", "moins"])
                && self.before_is(i - 1, &["en"])
                && lex.root(word, &["er"]).is_some()
                // `il semble de plus en plus voter à gauche`.
                && !self.near(i).any(|(_, t)| t.is(MODALS) || t.is(&["semble", "semblent", "vient", "viennent", "à", "pour", "de"])) =>
            {
                let fix = format!("{}é", word.strip_suffix("er").unwrap_or(word));
                self.mark(i, i, "Participe passé attendu", &[&fix]);
            }
            // `les travaux n'ont toujours pas commencer`.
            _ if lex.root(word, &["er"]).is_some() && gender::of(word, lex).is_none() && {
                let have = (1..=3).filter_map(|n| i.checked_sub(n)).find(|k| self.at(*k).is_some_and(|t| !t.is(ADVERBS)));
                have.is_some_and(|h| {
                    h + 1 < i
                        && (h + 1..=i).all(|k| self.at(k).is_some_and(|t| t.follows))
                        && self.at(h).is_some_and(|t| t.is(&["a", "ont", "avait", "avaient", "avons", "avez"]))
                        && self.before_is(h, &["n"])
                })
            } =>
            {
                let fix = format!("{}é", word.strip_suffix("er").unwrap_or(word));
                self.mark(i, i, "Participe passé après « avoir »", &[&fix]);
            }
            // `mal à tête`.
            "à" if self.before_is(i, &["mal"]) && self.next_is(i, &["tête", "gorge", "ventre", "dos"]) => {
                let fix = if self.next_is(i, &["tête", "gorge"]) { "à la" } else { "au" };
                self.mark(i, i, "Article manquant", &[fix]);
            }
            // `beaucoup de cadeau`.
            "de" | "d" if self.before_is(i, &["beaucoup", "plein", "tant", "trop", "combien", "assez", "tellement"]) => {
                if let Some(n) = self.next(i).filter(|n| n.is(COUNTED)) {
                    let fix = format!("{}{}", n.lower, if n.lower.ends_with("eau") || n.lower.ends_with("eu") { "x" } else { "s" });
                    self.mark(i + 1, i + 1, "Pluriel attendu", &[&fix]);
                }
            }
            _ => {}
        }
    }

    /// The tokens before `i` in its sentence, the nearest first.
    pub(super) fn back(&self, i: usize) -> impl Iterator<Item = (usize, &super::Token<'_>)> {
        let mut open = true;
        (0..i).rev().map_while(move |k| {
            let next = self.at(k + 1)?;
            let t = self.at(k)?;
            open &= !self.text.get(t.end..next.start).is_some_and(|gap| gap.contains(['.', '!', '?', '…', ';', ':', '\n']));
            open.then_some((k, t))
        })
    }

    /// [`Self::back`], no further than a long clause goes: the time a rule takes at each word can't
    /// grow with the sentence.
    pub(super) fn near(&self, i: usize) -> impl Iterator<Item = (usize, &super::Token<'_>)> {
        self.back(i).take(40)
    }

    /// `la voisine l'avais`, `les magasins serons`, `je vous envoi`, `eux qui a`.
    fn far_subject(&mut self, i: usize, word: &str, lex: &Lexicon) {
        let near: Vec<String> = self.back(i).take(6).map(|(_, t)| t.lower.clone()).collect();
        let heard = |list: &[&str]| near.iter().any(|w| list.contains(&w.as_str()));
        let first = near.first().map_or("", String::as_str);
        // The nearest word that isn't a pronoun before the verb.
        let subject = (0..4).filter_map(|n| i.checked_sub(n + 1)).find(|k| self.at(*k).is_some_and(|t| !t.is(CLITICS)));
        let follows = subject.is_some_and(|s| (s + 1..=i).all(|k| self.at(k).is_some_and(|t| t.follows)));
        let noun = subject.filter(|_| follows).and_then(|s| self.at(s)).is_some_and(|t| t.plain() && t.lower.chars().count() > 2);
        let article = |t: &super::Token| t.is(PLURAL) || t.is(&["les", "aux", "un", "l"]);
        if noun
            && !(word == "étais" && self.before(i).is_some_and(article))
            && !heard(&["je", "j", "tu", "moi", "toi", "qui", "que", "qu"])
            && !self.next_is(i, &["je", "tu"])
            && (FIRST_IMPERFECT.contains(&word)
                || (lex.root(word, &["ais"]).is_some() && !lex.0.is_entry(word) && !matches!(word, "niais" | "biais" | "relais" | "balais")))
            && let Some(stem) = word.strip_suffix('s')
            && subject.and_then(|s| self.at(s)).is_some_and(|t| !t.is(ADVERBS) && !t.is(NOT_A_NOUN) || t.is(&["monde", "personne", "rien", "cela"]))
        {
            let many = subject.is_some_and(|s| {
                self.at(s).is_some_and(|n| lex.singular(&n.lower).is_some()) && self.before(s).is_some_and(|d| d.is(PLURAL) || d.lower == "les")
            });
            let fix = if many { format!("{}ent", stem.strip_suffix('t').unwrap_or(stem)) } else { format!("{stem}t") };
            self.mark(i, i, "Accord du verbe avec son sujet", &[&fix]);
        }
        // `une première expérience serai un plus`.
        if noun
            && !heard(&["je", "j", "que", "qu", "qui"])
            && matches!(word, "serai" | "aurai" | "pourrai" | "devrai" | "ferai" | "irai" | "voudrai" | "faudrai")
            && !subject.is_some_and(|s| self.at(s).is_some_and(|n| lex.singular(&n.lower).is_some() || n.is(ADVERBS)))
        {
            let fix = format!("{word}t");
            self.mark(i, i, "Accord du verbe avec son sujet", &[&fix]);
        }
        if noun
            && !heard(&["nous"])
            && (OUR_FUTURE.contains(&word) || lex.root(word, &["erons"]).is_some() && lex.singular(word).is_none())
            && subject.is_some_and(|s| self.at(s).is_some_and(|n| lex.singular(&n.lower).is_some() || n.lower == "gens"))
            && let Some(stem) = word.strip_suffix("ons")
        {
            let fix = format!("{stem}ont");
            self.mark(i, i, "Accord du verbe avec son sujet", &[&fix]);
        }
        if let Some((_, form)) = NOUN_FOR_VERB.iter().find(|(n, _)| *n == word)
            && let Some(s) = (1..=3).filter_map(|n| i.checked_sub(n)).find(|s| self.subject(*s) && self.verb_of(*s) == Some(i))
        {
            let ending = if self.at(s).is_some_and(|s| s.lower == "tu") { "s" } else { "" };
            if !self.at(s).is_some_and(|s| s.is(&["ils", "elles"])) {
                let fix = format!("{form}{ending}");
                self.mark(i, i, "Accord du verbe avec son sujet", &[&fix]);
            }
        }
        if word == "qui" && matches!(first, "eux" | "elles" | "moi" | "toi" | "nous" | "vous") && heard(&["c", "est", "sont"]) {
            let row = match first {
                "eux" | "elles" => &["ont", "sont", "vont", "font", "peuvent", "veulent", "doivent"],
                "moi" => &["ai", "suis", "vais", "fais", "peux", "veux", "dois"],
                "toi" => &["as", "es", "vas", "fais", "peux", "veux", "dois"],
                "nous" => &["avons", "sommes", "allons", "faisons", "pouvons", "voulons", "devons"],
                _ => &["avez", "êtes", "allez", "faites", "pouvez", "voulez", "devez"],
            };
            if let Some(k) = self.verb_of(i)
                && let Some(verb) = ["a", "est", "va", "fait", "peut", "veut", "doit"].iter().position(|v| self.at(k).is_some_and(|t| t.lower == *v))
                && let Some(fix) = row.get(verb)
            {
                self.mark(k, k, "Accord du verbe avec son sujet", &[fix]);
            } else if matches!(first, "eux" | "elles") {
                self.agree_after(i, Person::Plural, lex);
            }
        }
    }

    /// The participle after `avoir` agrees with an object that comes before: `les fleurs que tu as
    /// acheté`, `je les ai vu`. And `les documents demander`.
    pub(super) fn past_participle(&mut self, i: usize, word: &str, lex: &Lexicon) {
        const HAVE: &[&str] = &["ai", "as", "a", "avons", "avez", "ont", "avais", "avait", "avions", "aviez", "avaient"];
        // Not with an infinitive after it, nor `pu`, `dû`, `voulu`… whose object may be unsaid.
        let agrees = (participle(word, lex) || super::usual::built(word))
            && !matches!(word, "fait" | "laissé" | "pu" | "dû" | "voulu" | "su" | "cru" | "dit" | "pensé" | "permis" | "fallu" | "eu" | "été")
            && !self.next(i).is_some_and(|n| {
                n.plain() && n.lower != "hier" && (n.lower.ends_with("er") || n.lower.ends_with("ir") || n.lower.ends_with("re"))
                    || n.is(&["à", "de", "d"])
            });
        let have = (1..=3)
            .filter_map(|n| i.checked_sub(n))
            .find(|k| self.at(*k).is_some_and(|t| !t.is(ADVERBS)))
            .filter(|k| agrees && self.at(*k).is_some_and(|t| t.is(HAVE)) && (k + 1..=i).all(|k| self.at(k).is_some_and(|t| t.follows)));
        if let Some(have) = have {
            // `ils nous ont invité`, not `il nous a parlé`.
            let direct =
                OF_PEOPLE.iter().any(|r| word.strip_suffix('é') == Some(*r)) && self.at(have).is_some_and(|h| h.is(&["a", "ont", "as", "avait"]));
            if self.before_is(have, &["les"]) || (direct && self.before_is(have, &["nous"])) {
                // Whether they are women isn't known: the masculine form.
                self.agreed(i, word, false, true);
                return;
            }
            let mut k = have;
            while k > 0 && self.before(k).is_some_and(|c| c.is(&["m", "t", "me", "te", "lui", "leur", "nous", "vous", "n", "ne"])) {
                k -= 1;
            }
            // `nous avons`: the pronoun is the subject.
            if self.at(have).is_some_and(|h| h.is(&["avons", "avez", "avions", "aviez"])) {
                k = have.saturating_sub(1);
            } else if self.before(k).is_some_and(|s| s.is(SUBJECTS)) {
                k = k.saturating_sub(1);
            } else {
                return;
            }
            if !self.before_is(k, &["que", "qu"]) || k < 3 {
                return;
            }
            let (Some(noun), Some(det)) = (self.before(k - 1), self.before(k.saturating_sub(2))) else { return };
            let many = det.is(PLURAL) || det.lower == "les";
            let one = if many { lex.singular(&noun.lower).or_else(|| noun.lower.strip_suffix('x')) } else { Some(noun.lower.as_str()) };
            // `je dis à la fille que tu as mangé`: said to someone.
            // `une fois qu'elle avait saigné`, `une note qu'il avait prié Négrel de lire`.
            let object = self.next(i).is_some_and(|n| n.is(&["le", "la", "les", "l", "un", "une", "des", "du", "son", "sa", "ses"]) || !n.plain());
            if object
                || !noun.plain()
                || noun.is(&["fois", "jour", "jours", "mois", "ans", "années", "semaines"])
                || self.before(k.saturating_sub(3)).is_some_and(|b| b.is(&["à", "que", "dire"]))
                || det.is(&["un", "le"]) && !many
            {
                return;
            }
            let single = det.is(&["la", "une", "cette", "ma", "ta", "sa", "l", "notre", "votre"]);
            let Some(gender) = one.and_then(|n| gender::of(n, lex)).filter(|_| many || single) else { return };
            self.agreed(i, word, gender == Gender::Feminine, many);
            return;
        }
        if let Some(root) = lex.root(word, &["er"]).filter(|_| gender::of(word, lex).is_none() && !lex.0.check(&format!("{word}s")))
            && let Some(noun) = self.before(i)
            && noun.plain()
            && !noun.is(&["fois", "pouvoir", "bouton"])
            && !noun.is(NOT_A_NOUN)
            && !noun.is(ADVERBS)
            && i >= 2
            && let Some(det) = self.before(i - 1)
            && self.next(i).is_none_or(|n| n.is(&["et", "ou", "avant", "par", "pour", "dans", "à", "en", "sur"]))
        {
            let many = det.is(PLURAL) || det.lower == "les";
            let single = det.is(&["une", "un", "la", "le", "cette", "ce", "ma", "mon", "sa", "son"]);
            let one = if many { lex.singular(&noun.lower) } else { single.then_some(noun.lower.as_str()) };
            let Some(gender) = one.and_then(|n| gender::of(n, lex)) else { return };
            // `faire une personne attendre`, `voir les enfants jouer`, `pour les faire manger`.
            let wanted = |t: &super::Token| {
                PERCEPTION.iter().any(|p| t.lower.starts_with(p))
                    || t.is(MODALS)
                    || t.is(&["sens", "sent", "que", "qu", "comment", "où", "quoi", "puis"])
            };
            if self.back(i - 1).take(9).any(|(_, t)| wanted(t)) {
                return;
            }
            let ending = match (gender == Gender::Feminine, many) {
                (true, true) => "ées",
                (true, false) => "ée",
                (false, true) => "és",
                (false, false) => "é",
            };
            let fix = format!("{root}{ending}");
            self.mark(i, i, "Participe passé attendu", &[&fix]);
        }
    }

    fn agreed(&mut self, i: usize, word: &str, feminine: bool, many: bool) {
        let mut fix = word.to_string();
        if feminine {
            fix.push('e');
        }
        if many && !fix.ends_with('s') {
            fix.push('s');
        }
        if fix != word {
            self.mark(i, i, "Accord du participe passé", &[&fix]);
        }
    }

    /// `j'ai perdue mon téléphone`: nothing to agree with before `avoir`.
    fn object_after(&mut self, i: usize, word: &str, lex: &Lexicon) {
        let Some(base) = ["es", "e", "s"].iter().filter_map(|e| word.strip_suffix(e)).find(|b| participle(b, lex)) else { return };
        let have =
            i.checked_sub(1).filter(|h| self.at(*h).is_some_and(|t| t.is(&["ai", "as", "a", "avons", "avez", "ont", "avait", "avais", "avaient"])));
        let Some(have) = have.filter(|h| self.at(i).is_some_and(|t| t.follows) && self.before(*h).is_some()) else { return };
        let subject = self.before_is(have, SUBJECTS)
            || (self.before_is(have, &["nous"]) && self.at(have).is_some_and(|h| h.lower == "avons"))
            || (self.before_is(have, &["vous"]) && self.at(have).is_some_and(|h| h.lower == "avez"));
        let object = self.next_is(
            i,
            &[
                "le", "la", "les", "l", "un", "une", "des", "du", "mon", "ma", "mes", "ton", "ta", "tes", "son", "sa", "ses", "nos", "vos", "leur",
                "leurs", "ce", "cette", "ces",
            ],
        );
        if subject && object && !self.before_is(have - 1, &["que", "qu"]) && !lex.0.is_entry(word) {
            let fix = base.to_string();
            self.mark(i, i, "Participe passé invariable", &[&fix]);
        }
    }

    /// `vos vacances se sont bien passés`, `les tartes sont brulés`: the gender of the noun.
    fn arrived(&mut self, i: usize, word: &str, lex: &Lexicon) {
        let Some(root) = lex.root(word, &["é", "és", "er"]) else { return };
        if self.next_is(i, &["le", "la", "les", "l", "un", "une", "des", "leur", "leurs"]) {
            return;
        }
        let be = (1..=3).filter_map(|n| i.checked_sub(n)).find(|k| self.at(*k).is_some_and(|t| !t.is(ADVERBS)));
        let Some(be) = be.filter(|k| (k + 1..=i).all(|k| self.at(k).is_some_and(|t| t.follows))) else { return };
        if !self.at(be).is_some_and(|t| t.is(&["sont", "étaient", "seront", "seraient"])) {
            return;
        }
        let end = if self.before_is(be, &["se", "ne", "s"]) { be - 1 } else { be };
        let (Some(noun), Some(first)) = (self.before(end), end.checked_sub(2)) else { return };
        let plural = self.at(first).is_some_and(|d| d.is(PLURAL) || d.lower == "les") && noun.plain();
        // `la fin des vacances`: the subject is further back.
        if !plural
            || self.before_is(first, &["de", "et", "ou", "avec", "dans", "sur", "pour", "par", "à"])
            || self.at(first).is_some_and(|d| d.lower == "des" && d.follows)
        {
            return;
        }
        if lex.singular(&noun.lower).and_then(|n| gender::of(n, lex)) == Some(Gender::Feminine) {
            let fix = format!("{root}ées");
            self.mark(i, i, "Accord du participe passé", &[&fix]);
        }
    }

    /// `heureux de vous rencontrez`, `ça va être compliquer`, `nous avons mangé et jouer`.
    fn infinitive_or_not(&mut self, i: usize, word: &str, lex: &Lexicon) {
        if let Some(root) = lex.root(word, &["é", "ez"]) {
            let first = (1..=3).filter_map(|n| i.checked_sub(n)).find(|k| self.at(*k).is_some_and(|t| !t.is(CLITICS)));
            let Some(p) = first.filter(|p| *p + 1 < i && (p + 1..=i).all(|k| self.at(k).is_some_and(|t| t.follows))) else { return };
            // `pour les blessés`, `de la fermée`: an article, unless the ending is that of a verb.
            let article = self.before_is(i, &["le", "la", "les", "l", "leur"]) && word.ends_with('é');
            let asks = self.at(p).is_some_and(|t| t.is(&["de", "pour", "à", "sans"]) || t.is(MODALS) || t.is(WISHES))
                || (self.at(p).is_some_and(|t| t.is(&["tu", "il", "elle", "vous", "on"])) && self.before(p).is_some_and(|m| m.is(MODALS)))
                // `peux-tu m'envoyé`.
                || self.at(p).is_some_and(|t| t.lower.split_once('-').is_some_and(|(m, _)| MODALS.contains(&m)));
            // `le toit est quant à lui orné de tuiles`.
            let as_for = self.at(p).is_some_and(|t| t.lower == "à") && self.before_is(p, &["quant"]);
            if asks && !article && !as_for {
                let fix = format!("{root}er");
                self.mark(i, i, "Infinitif attendu", &[&fix]);
            }
            return;
        }
        let Some(root) = lex.root(word, &["er"]).filter(|_| gender::of(word, lex).is_none()) else { return };
        let k = (1..=3).filter_map(|n| i.checked_sub(n)).find(|k| self.at(*k).is_some_and(|t| !t.is(ADVERBS)));
        let Some(k) = k.filter(|k| (k + 1..=i).all(|k| self.at(k).is_some_and(|t| t.follows))) else { return };
        // `peut être manger` may be `peut-être`.
        // `je serais rester`, `vous êtes inviter`.
        const BE: &[&str] = &["serais", "seras", "serai", "serez", "serons", "sois", "soient", "étais", "étions", "étiez", "êtes", "sommes", "suis"];
        if !matches!(word, "officier" | "reporter" | "conseiller") && self.at(k).is_some_and(|t| t.is(BE)) {
            let ending = if self.at(k).is_some_and(|t| t.is(&["serons", "soient", "étions", "sommes", "serez", "êtes"])) { "és" } else { "é" };
            let fix = format!("{root}{ending}");
            self.mark(i, i, "Participe passé après « être »", &[&fix]);
            return;
        }
        if !matches!(word, "officier" | "reporter" | "conseiller")
            && self.at(k).is_some_and(|t| t.lower == "être" && t.text == "être")
            && !self.before_is(k, &["peut", "l", "un", "tout", "bien"])
        {
            let fix = format!("{root}é");
            self.mark(i, i, "Participe passé après « être »", &[&fix]);
            return;
        }
        if self.at(k).is_some_and(|t| t.is(&["et", "ou"])) && k + 1 == i {
            // The verb before `et`, when it is a participle after `avoir` and nothing between asks
            // for an infinitive.
            let mut verb = false;
            let past = self.back(k).take(9).find_map(|(_, t)| {
                if t.is(&["ai", "as", "a", "avons", "avez", "ont"]) {
                    return Some(verb);
                }
                verb |= participle(&t.lower, lex);
                let asks = t.is(&["pour", "à", "de", "sans", "d"]) || t.is(MODALS) || ["er", "ir", "re"].iter().any(|e| t.lower.ends_with(e));
                asks.then_some(false)
            });
            if past == Some(true) {
                let fix = format!("{root}é");
                self.mark(i, i, "Participe passé après « avoir »", &[&fix]);
            }
        }
    }

    /// `il faut que je fais`, `si j'avais su, je serai venu`, `tu devrai`.
    fn mood(&mut self, i: usize, subject: &str) {
        let Some(k) = self.verb_of(i) else { return };
        let Some(verb) = self.at(k).map(|v| v.lower.clone()) else { return };
        let person = match subject {
            "je" | "j" => 0,
            "tu" => 1,
            "il" | "elle" | "on" => 2,
            _ => 3,
        };
        let wants = self.before_is(i, &["que", "qu"])
            && i >= 2
            && self.before(i - 1).is_some_and(|w| {
                w.is(&["faut", "faudrait", "fallait", "faudra", "veux", "veut", "voudrais", "voudrait", "aimerais", "avant", "bien", "pour", "afin"])
            });
        // `on voit bien que tu es là`, `il veut bien que`: only `bien que` that opens its clause.
        let concession = !self.before_is(i.saturating_sub(1), &["bien"])
            || (self.opens_clause(i.saturating_sub(2)) && !self.before_is(i.saturating_sub(2), &["si"]));
        if wants
            && concession
            && let Some((_, forms)) = SUBJUNCTIVE.iter().find(|(from, _)| from.contains(&verb.as_str()))
            && let Some(form) = forms.get(person)
            // `il faut qu'ils prennent` already is one.
            && *form != verb
        {
            // `que j'ai` keeps its elision, `que je suis` has none to gain.
            self.mark(k, k, "Subjonctif attendu", &[form]);
            return;
        }
        // `je te montrerez`.
        if person == 0
            && let Some(stem) = verb.strip_suffix("rez")
        {
            let fix = format!("{stem}rai");
            self.mark(k, k, "Accord du verbe avec son sujet", &[&fix]);
            return;
        }
        if person < 2 && verb.ends_with("rai") {
            let supposed = self.back(i).take(24).any(|(n, t)| {
                t.is(&["si", "s"])
                    && self
                        .next(n)
                        .is_some_and(|w| w.is(&["je", "j", "tu", "nous", "vous", "on", "elle", "elles", "il", "ils", "c", "ça", "les", "le", "la"]))
                    && (t.lower == "si" || self.next_is(n, &["il", "ils"]))
                    // The verb of that clause, past its noun (`si les enfants étaient`).
                    && self
                        .verb_of(if self.next_is(n, &["les", "le", "la"]) { n + 2 } else { n + 1 })
                        .is_some_and(|m| m < i && self.at(m).is_some_and(|v| imperfect(&v.lower)))
            });
            // `j'aimerai savoir`; `je t'aimerai toujours` is a promise.
            let asks = self.next(k).is_some_and(|n| ["er", "ir", "re"].iter().any(|e| n.lower.ends_with(e)) || n.is(&["que", "qu"]));
            let polite = asks && matches!(verb.as_str(), "aimerai" | "souhaiterai" | "voudrai");
            if person == 1 || supposed || polite {
                let fix = format!("{verb}s");
                self.mark(k, k, "Conditionnel attendu", &[&fix]);
            }
        }
    }

    /// `je sais pas`: `ne` is said to be there when written.
    fn missing_ne(&mut self, i: usize) {
        let Some(k) = self.verb_of(i) else { return };
        if (i + 1..=k).any(|n| self.at(n).is_some_and(|t| t.is(NE)))
            || !self.next_is(k, &["pas", "rien", "jamais"])
            || self.next_is(k + 1, &["mal", "que", "qu"])
            // `on y compte pas moins de dix villages`.
            || (self.next_is(k + 1, &["moins"]) && self.next_is(k + 2, &["de", "d"]))
            // `il va pas à pas`.
            || (self.next_is(k + 1, &["à"]) && self.next_is(k + 2, &["pas"]))
            // `il a rien d'autre`, but `je suis pas d'accord`.
            || (!self.next_is(k, &["pas"]) && self.next_is(k + 1, &["à", "de", "d", "un", "une"]))
        {
            return;
        }
        // `le plus grand que j'aie jamais vu` has no `ne`.
        if self.next_is(k, &["jamais"]) && !self.starts_sentence(i) {
            return;
        }
        // `J'espère pas.`
        if self.at(k).is_some_and(|v| v.lower == "espère") {
            return;
        }
        let (Some(s), Some(n)) = (self.at(i), self.at(i + 1)) else { return };
        let subject = if s.lower == "j" { "je" } else { s.lower.as_str() }.to_string();
        let next = n.lower.clone();
        // `j’hallucine` shows that its `h` is mute; a lone `J` shows nothing.
        if (s.lower == "j" && n.joined) || ne_elides(&next) {
            self.mark(i, i + 1, "Négation incomplète", &[&format!("{subject} n’{next}")]);
        } else {
            self.mark(i, i, "Négation incomplète", &[&format!("{subject} ne")]);
        }
    }

    /// `peut tu`, `avez vous`: a hyphen joins the verb and its subject.
    fn inversion(&mut self, i: usize, word: &str) {
        let asked = self.starts_sentence(i) || self.before_is(i, &["comment", "où", "quand", "pourquoi", "combien", "quoi"]);
        if !asked || !self.at(i).is_some_and(|t| t.text.chars().skip(1).all(char::is_lowercase)) {
            return;
        }
        if let Some((_, verb)) = BEFORE_TU.iter().find(|(from, _)| *from == word)
            && self.next_is(i, &["tu"])
        {
            self.mark(i, i + 1, "Trait d’union avant le pronom", &[&format!("{verb}-tu")]);
        } else if BEFORE_VOUS.contains(&word)
            && self.next_is(i, &["vous"])
            // `allez vous cacher`.
            && !(word == "allez" && self.next(i + 1).is_some_and(|n| ["er", "ir", "re"].iter().any(|e| n.lower.ends_with(e))))
        {
            self.mark(i, i + 1, "Trait d’union avant le pronom", &[&format!("{word}-vous")]);
        }
    }
}

/// Words that hyphens join, when what is before and after allows no other reading.
impl Checker<'_> {
    fn hyphens(&mut self, i: usize, word: &str, lex: &Lexicon) {
        let next = |n: usize, list: &[&str]| self.next_is(i + n, list);
        let (last, fix): (usize, String) = match word {
            "grand" | "arrière" if next(0, &["mère", "père", "mères", "pères", "parents", "oncle", "tante"]) => {
                let Some(n) = self.next(i) else { return };
                let plural = n.lower.ends_with('s');
                (i + 1, format!("{word}{}-{}", if plural && word == "grand" { "s" } else { "" }, n.lower))
            }
            // `est ce que`, `qu'est ce qu'il y a`.
            // `c'est ce que je dis`, `l'homme est ce qu'il fait` are right.
            "est"
                if next(0, &["ce"])
                    && next(1, &["que", "qu", "qui"])
                    && (self.starts_sentence(i)
                        || self.before_is(i, &["quand", "où", "comment", "pourquoi", "combien"])
                        || (self.before_is(i, &["qu"])
                            && (self.starts_sentence(i - 1)
                                || self.at(i - 1).is_some_and(|q| !q.follows)
                                || self.before_is(i - 1, &["mais", "et", "alors"])))) =>
            {
                (i + 1, "est-ce".into())
            }
            // `est t'il`, `a t'on`, `va t elle`.
            "est" | "a" | "va" | "aura" | "sera" | "fera" | "pourra" | "faudra" | "ira" if next(0, &["t"]) && next(1, &["il", "elle", "on"]) => {
                let Some(who) = self.at(i + 2) else { return };
                (i + 2, if word == "est" { format!("est-{}", who.lower) } else { format!("{word}-t-{}", who.lower) })
            }
            "sont" | "ont" | "font" | "vont" | "est" if next(0, &["t"]) && next(1, &["ils", "elles"]) => {
                let Some(who) = self.at(i + 2) else { return };
                (i + 2, format!("{word}-{}", who.lower))
            }
            "c" if next(0, &["est"])
                && next(1, &["à", "a"])
                && next(2, &["dire"])
                && !self.at(i + 4).is_some_and(|n| n.follows && n.is(&["la", "les", "ce"])) =>
            {
                (i + 3, "c’est-à-dire".into())
            }
            "vis" if next(0, &["à", "a"]) && next(1, &["vis"]) => (i + 2, "vis-à-vis".into()),
            "là" if next(0, &["bas", "haut"]) => (i + 1, format!("là-{}", self.at(i + 1).map_or("", |n| &n.lower))),
            // `ce jour là`.
            "ce" | "cet" | "cette" | "ces"
                if next(1, &["là"]) && self.next(i).is_some_and(|n| n.plain() && !n.is(NOT_A_NOUN)) && !self.at(i + 3).is_some_and(|n| n.follows) =>
            {
                let (Some(det), Some(noun)) = (self.at(i), self.at(i + 1)) else { return };
                (i + 2, format!("{} {}-là", det.lower, noun.lower))
            }
            // `dix neuvième`, `vingt deux`.
            "dix" if next(0, &["sept", "huit", "neuf", "septième", "huitième", "neuvième"]) => {
                (i + 1, format!("dix-{}", self.at(i + 1).map_or("", |n| &n.lower)))
            }
            "vingt" | "trente" | "quarante" | "cinquante" | "soixante"
                if next(0, &["deux", "trois", "quatre", "cinq", "six", "sept", "huit", "neuf", "dix"]) =>
            {
                (i + 1, format!("{word}-{}", self.at(i + 1).map_or("", |n| &n.lower)))
            }
            // `appel moi quand tu peux`.
            "appel" | "rappel" | "envoi" | "conseil" | "réveil" if self.starts_sentence(i) && next(0, &["moi", "nous", "les", "le", "la"]) => {
                let form = NOUN_FOR_VERB.iter().find(|(n, _)| *n == word).map_or("", |(_, v)| v);
                (i + 1, format!("{form}-{}", self.at(i + 1).map_or("", |n| &n.lower)))
            }
            "là" | "la" if next(0, &["dessus", "dessous", "dedans"]) => (i + 1, format!("là-{}", self.at(i + 1).map_or("", |n| &n.lower))),
            "au" if next(0, &["dessus", "dessous", "delà"]) => (i + 1, format!("au-{}", self.at(i + 1).map_or("", |n| &n.lower))),
            "celui" | "celle" | "ceux" | "celles" if next(0, &["ci", "là"]) => {
                (i + 1, format!("{word}-{}", self.at(i + 1).map_or("", |n| &n.lower)))
            }
            "après" if next(0, &["midi"]) && self.before_is(i, &["cet", "cette", "l", "un", "une", "d", "chaque", "hier", "demain"]) => {
                (i + 1, "après-midi".into())
            }
            "rendez"
                if next(0, &["vous"])
                    && self.before_is(
                        i,
                        &[
                            "un", "le", "mon", "ton", "son", "du", "de", "des", "au", "ce", "ai", "a", "as", "avait", "avais", "avons", "avez",
                            "notre", "votre",
                        ],
                    ) =>
            {
                (i + 1, "rendez-vous".into())
            }
            "quelques" if next(0, &["uns", "unes"]) => (i + 1, format!("quelques-{}", self.at(i + 1).map_or("", |n| &n.lower))),
            // `faut il venir ?`, `où peut on manger ?`.
            "faut" | "peut" | "doit" | "est" | "sont" | "veut" | "fait" | "sait" | "vient" | "ont" | "était" | "pourrait" | "serait"
                if next(0, &["il", "elle", "on", "ils", "elles"])
                    && (self.starts_sentence(i) || self.before_is(i, &["comment", "où", "quand", "pourquoi", "combien", "quoi"])) =>
            {
                (i + 1, format!("{word}-{}", self.at(i + 1).map_or("", |n| &n.lower)))
            }
            // `prends soin de toi et donne moi des nouvelles`.
            "donne" | "donnez" | "dis" | "dites" | "envoie" | "envoyez" | "appelle" | "appelez"
                if next(0, &["moi"]) && self.before_is(i, &["et", "puis", "alors"]) =>
            {
                (i + 1, format!("{word}-moi"))
            }
            _ => {
                // `dite moi`, `appelez moi`, `dépêche toi`.
                if !self.starts_sentence(i) || !next(0, &["moi", "toi"]) || self.at(i).is_some_and(|t| t.text.chars().skip(1).any(char::is_uppercase))
                {
                    return;
                }
                let order = matches!(
                    word,
                    "dite"
                        | "dites"
                        | "dis"
                        | "fais"
                        | "faites"
                        | "rends"
                        | "assieds"
                        | "tais"
                        | "souviens"
                        | "crois"
                        | "permets"
                        | "permettez"
                        | "attends"
                ) || (lex.root(word, &["e", "ez"]).is_some() && !lex.0.is_entry(word));
                let Some(who) = self.next(i).filter(|_| order) else { return };
                (i + 1, format!("{}-{}", if word == "dite" { "dites" } else { word }, who.lower))
            }
        };
        self.mark(i, last, "Trait d’union", &[&fix]);
    }
}

/// Is `word` a past participle in the masculine singular?
pub(super) fn participle(word: &str, lex: &Lexicon) -> bool {
    lex.root(word, &["é"]).is_some()
        || BARE_PARTICIPLES.contains(&word)
        || matches!(
            word,
            "vu" | "lu"
                | "reçu"
                | "perdu"
                | "vendu"
                | "entendu"
                | "attendu"
                | "rendu"
                | "bu"
                | "connu"
                | "choisi"
                | "fini"
                | "pris"
                | "mis"
                | "appris"
                | "compris"
                | "écrit"
                | "offert"
                | "ouvert"
                | "fait"
                | "dit"
                | "eu"
                | "su"
                | "cru"
                | "pu"
                | "dû"
                | "voulu"
        )
}

#[cfg(test)]
mod tests {
    use crate::fr::context::tests::{one, quiet};

    #[test]
    fn a_verb_agrees_past_the_pronouns_and_after_eux_qui() {
        one("La voiture nous avais plu.", "avais", "avait");
        one("Les avions les avais vus.", "avais", "avaient");
        one("Les enfants serons contents.", "serons", "seront");
        one("Je vous envoi la porte.", "envoi", "envoie");
        one("C'est eux qui a la voiture.", "a", "ont");
        one("Je te porterez.", "porterez", "porterai");
        quiet(&[
            "Moi, la voiture, je l'avais vue.",
            "Toi et la porte, tu avais peur.",
            "C'est lui qui a la voiture.",
            "Nous, les hommes, serons là.",
        ]);
    }

    #[test]
    fn a_participle_agrees_with_the_object_before_avoir() {
        one("Les voitures que tu as fermé.", "fermé", "fermées");
        one("La porte que j'ai fermé hier.", "fermé", "fermée");
        one("Je les ai vu hier.", "vu", "vus");
        one("J'ai fermée la porte.", "fermée", "fermé");
        quiet(&[
            "Les hommes que j'ai vu manger.",
            "Une fois que j'ai fermé la porte.",
            "Il les a fait manger.",
            "Les voitures que tu as fermées.",
            "Il nous a parlé.",
        ]);
    }

    #[test]
    fn infinitive_and_participle_past_the_pronouns() {
        one("Je suis là pour vous aimez.", "aimez", "aimer");
        one("Peux-tu me porté la montre ?", "porté", "porter");
        one("Il a mangé et travailler.", "travailler", "travaillé");
        one("Il va être blesser.", "blesser", "blessé");
        one("Une porte fermer et une montre.", "fermer", "fermée");
        quiet(&[
            "Il a mangé pour porter et travailler.",
            "Je regarde les enfants manger et travailler.",
            "C'est pour les blessés.",
            "Il va manger et travailler.",
        ]);
    }

    #[test]
    fn moods() {
        one("Il faut que je fais attention.", "fais", "fasse");
        one("Il faudrait que tu peux.", "peux", "puisses");
        one("Si j'avais su, je serai venu.", "serai", "serais");
        one("Tu devrai manger.", "devrai", "devrais");
        quiet(&["Je crois que tu peux.", "Si tu viens, je serai là.", "Je sais bien que tu es là.", "Je t'aimerai toujours."]);
        one("Il faut qu'ils prend la voiture.", "prend", "prennent");
        one("Si nous avions su, je serai venu.", "serai", "serais");
        one("Si les enfants étaient là, je serai content.", "serai", "serais");
        quiet(&[
            "Il faut qu'ils prennent la voiture.",
            "Si tu prends les provisions, je serai là.",
            "Si je vais là-bas, je serai content.",
            "S'il fait beau, je serai là.",
            "Si nous oublions la porte, je serai là.",
        ]);
    }

    #[test]
    fn negation_is_whole() {
        one("Je sais pas.", "Je", "Je ne");
        one("J'ai pas faim.", "J'ai", "Je n’ai");
        one("On y va pas.", "On y", "On n’y");
        one("Je suis pas d'accord.", "Je", "Je ne");
        one("Je hais pas Paul.", "Je", "Je ne");
        one("Il hypothèque pas la maison.", "Il hypothèque", "Il n’hypothèque");
        one("J'hallucine pas.", "J'hallucine", "Je n’hallucine");
        one("Il habite pas là.", "Il habite", "Il n’habite");
        // A lone `J` shows nothing of the letter after it.
        one("J vais pas.", "J", "Je ne");
        quiet(&["Je ne sais pas.", "Il va pas à pas.", "C'est le plus petit que j'aie jamais vu.", "J'ai rien que ça."]);
    }

    #[test]
    fn hyphens() {
        one("Peut tu manger ?", "Peut tu", "Peux-tu");
        one("Est ce que tu manges ?", "Est ce", "Est-ce");
        one("Faut il manger ?", "Faut il", "Faut-il");
        one("Dite moi tout.", "Dite moi", "Dites-moi");
        one("Comment va t'il ?", "va t'il", "va-t-il");
        quiet(&["C'est ce que je mange.", "L'homme est ce qu'il mange.", "Il dit que tu peux.", "Allez vous porter là."]);
    }

    #[test]
    fn a_past_historic_is_not_a_participle_without_its_auxiliary() {
        quiet(&["Je les pris dans mes bras.", "Tu les mis sur la table.", "Je la compris enfin.", "Je les appris vite."]);
        one("Je la vu hier.", "la", "l’ai");
        // The third person is `prit`.
        one("Il les pris dans ses bras.", "les", "l’a");
    }

    #[test]
    fn a_homophone_is_not_read_as_a_verb() {
        one("La porte a coté de la rue.", "a coté", "à côté");
    }

    #[test]
    fn words_told_by_their_neighbours() {
        one("Une montre don il parle.", "don", "dont");
        one("Il aime sa !", "sa", "ça");
        one("Les enfants non pas mangé.", "non", "n’ont");
        one("La semaine passé.", "passé", "passée");
        one("Beaucoup de problème.", "problème", "problèmes");
        one("Ils l'on mangé.", "on", "ont");
        quiet(&[
            "Un don il y a trois ans.",
            "Il aime sa voiture.",
            "Il a beaucoup de peine.",
            "Il a beaucoup de confiture.",
            "Il a, quand à trois ans il mangeait, porté.",
        ]);
    }
}
