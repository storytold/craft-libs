//! Mistakes that turn up in everyday letters and messages: a verb after a noun (`ma sœur attends`),
//! words that a hyphen joins (`ci joint`), participles and infinitives past `y` and `pas`.

use super::{ADVERBS, CLITICS, COLLECTIVE, Checker, Lexicon, NOT_A_NOUN, NUMBERS, SUBJECTS};
use crate::fr::gender;
use crate::fr::verbs::{Person, agree};

/// Determiners of one thing.
const ONE: &[&str] = &["le", "la", "l", "un", "une", "mon", "ma", "ton", "ta", "son", "sa", "notre", "votre", "leur", "ce", "cet", "cette", "chaque"];
/// Verb forms of `je` and `tu` that are nothing else after a noun (not `vis`, `sens`, `cours`).
const OF_YOU: &[&str] = &[
    "ai",
    "as",
    "vas",
    "fais",
    "peux",
    "veux",
    "dois",
    "sais",
    "vois",
    "crois",
    "pars",
    "sors",
    "dors",
    "sers",
    "mets",
    "permets",
    "promets",
    "prends",
    "comprends",
    "apprends",
    "attends",
    "entends",
    "descends",
    "vends",
    "rends",
    "perds",
    "réponds",
    "dépends",
    "défends",
    "viens",
    "deviens",
    "reviens",
    "tiens",
    "écris",
    "connais",
    "reçois",
    "bois",
    "étais",
    "avais",
    "faisais",
    "allais",
    "venais",
    "voulais",
    "pouvais",
    "devais",
    "savais",
    "disais",
    "serais",
    "aurais",
    "pourrais",
    "devrais",
    "voudrais",
    "ferais",
    "irais",
    "viendrais",
];
/// Nouns that say when: the verb after one may have another subject, or be an order.
const WHEN: &[&str] = &[
    "matin",
    "soir",
    "midi",
    "jour",
    "nuit",
    "semaine",
    "mois",
    "an",
    "année",
    "fois",
    "moment",
    "instant",
    "lendemain",
    "veille",
    "après-midi",
    "lundi",
    "mardi",
    "mercredi",
    "jeudi",
    "vendredi",
    "samedi",
    "dimanche",
    "temps",
    "heure",
    "minute",
    "fin",
    "début",
];
/// Words that open a clause whose subject comes next.
const OPENERS: &[&str] = &["que", "qu", "quand", "si", "car", "mais", "parce", "puisque", "lorsque", "comme", "donc"];
/// `construis` for `construit`.
const BUILT: &[&str] = &[
    "construis",
    "reconstruis",
    "conduis",
    "produis",
    "reproduis",
    "traduis",
    "détruis",
    "réduis",
    "séduis",
    "introduis",
    "instruis",
    "cuis",
    "déduis",
];
/// Feelings and judgements whose `que` takes the subjunctive.
const MOVED: &[&str] = &[
    "content",
    "contente",
    "contents",
    "contentes",
    "heureux",
    "heureuse",
    "ravi",
    "ravie",
    "ravis",
    "triste",
    "déçu",
    "déçue",
    "désolé",
    "désolée",
    "surpris",
    "surprise",
    "étonné",
    "étonnée",
    "fier",
    "fière",
    "peur",
    "dommage",
    "important",
    "normal",
    "possible",
    "impossible",
    "nécessaire",
    "bizarre",
    "étonnant",
    "indispensable",
    "envie",
];
/// Colours after a feminine noun.
const COLOURS: &[(&str, &str)] =
    &[("vert", "verte"), ("blanc", "blanche"), ("noir", "noire"), ("gris", "grise"), ("bleu", "bleue"), ("violet", "violette"), ("brun", "brune")];
/// The verb before `-tu`, by the form that sounds like it.
const ASKED: &[(&str, &str)] = &[
    ("peut", "peux"),
    ("veut", "veux"),
    ("sait", "sais"),
    ("fait", "fais"),
    ("vient", "viens"),
    ("doit", "dois"),
    ("a", "as"),
    ("est", "es"),
    ("va", "vas"),
    ("prend", "prends"),
    ("comprend", "comprends"),
    ("met", "mets"),
    ("voit", "vois"),
    ("croit", "crois"),
    ("dit", "dis"),
    ("pense", "penses"),
    ("aime", "aimes"),
    ("mange", "manges"),
    ("trouve", "trouves"),
    ("connait", "connais"),
    ("connaît", "connais"),
    ("était", "étais"),
    ("avait", "avais"),
    ("pourrait", "pourrais"),
    ("voudrait", "voudrais"),
    ("devrait", "devrais"),
    ("ira", "iras"),
    ("sera", "seras"),
    ("viendra", "viendras"),
    ("pourra", "pourras"),
    ("fera", "feras"),
];
/// Common misspellings that are no words, with what they stand for.
const MISSPELLED: &[(&str, &str)] = &[
    ("apres", "après"),
    ("tres", "très"),
    ("deja", "déjà"),
    ("dès-que", "dès que"),
    ("etais", "étais"),
    ("etait", "était"),
    ("etre", "être"),
    ("pouriez-vous", "pourriez-vous"),
    ("pouriez", "pourriez"),
    ("pourait", "pourrait"),
    ("pourais", "pourrais"),
    ("pouraient", "pourraient"),
    ("malgrès", "malgré"),
    ("malgres", "malgré"),
    ("parmis", "parmi"),
    ("cest", "c’est"),
    ("cetait", "c’était"),
    ("cétait", "c’était"),
    ("jai", "j’ai"),
    ("javais", "j’avais"),
    ("jaime", "j’aime"),
    ("jaimerais", "j’aimerais"),
    ("jespère", "j’espère"),
    ("quil", "qu’il"),
    ("quils", "qu’ils"),
    ("quelle-même", "qu’elle-même"),
    ("daccord", "d’accord"),
    ("dabord", "d’abord"),
    ("aujourdhui", "aujourd’hui"),
    ("aujourdui", "aujourd’hui"),
    ("biensur", "bien sûr"),
    ("biensûr", "bien sûr"),
    ("parceque", "parce que"),
    ("quelquechose", "quelque chose"),
    ("enfaite", "en fait"),
    ("enfait", "en fait"),
    ("peutetre", "peut-être"),
    ("peutêtre", "peut-être"),
    ("davantages", "davantage"),
    ("dilemne", "dilemme"),
    ("hormi", "hormis"),
    ("ormis", "hormis"),
    ("quelqun", "quelqu’un"),
    ("quelquun", "quelqu’un"),
    ("lorsquil", "lorsqu’il"),
    ("puisquil", "puisqu’il"),
    ("nest", "n’est"),
    ("nai", "n’ai"),
    ("tout-à-fait", "tout à fait"),
    ("bientot", "bientôt"),
    ("plustot", "plutôt"),
    ("vraiement", "vraiment"),
    ("apparament", "apparemment"),
    ("notament", "notamment"),
    ("évidament", "évidemment"),
    ("cordialment", "cordialement"),
];
/// Forms of `avoir` before a participle.
const HAVE: &[&str] = &["ai", "as", "a", "avons", "avez", "ont", "avais", "avait", "avions", "aviez", "avaient", "aurais", "aurait"];
/// The subjunctive of `nous` and `vous` where it isn't the imperfect.
const WE_SUBJUNCTIVE: &[(&str, &str)] = &[
    ("sommes", "soyons"),
    ("êtes", "soyez"),
    ("avons", "ayons"),
    ("avez", "ayez"),
    ("faisons", "fassions"),
    ("faites", "fassiez"),
    ("pouvons", "puissions"),
    ("pouvez", "puissiez"),
    ("savons", "sachions"),
    ("savez", "sachiez"),
    ("allons", "allions"),
    ("allez", "alliez"),
    ("venons", "venions"),
    ("venez", "veniez"),
    ("prenons", "prenions"),
    ("prenez", "preniez"),
    ("devons", "devions"),
    ("devez", "deviez"),
    ("mettons", "mettions"),
    ("mettez", "mettiez"),
    ("dites", "disiez"),
    ("partez", "partiez"),
    ("partons", "partions"),
];

/// Is `word` the participle of one of [`BUILT`] (`construit`)?
pub(super) fn built(word: &str) -> bool {
    word.strip_suffix('t').is_some_and(|w| BUILT.iter().any(|b| b.strip_suffix('s') == Some(w)))
}

impl Checker<'_> {
    pub(super) fn usual(&mut self, i: usize, word: &str, lex: &Lexicon, dictionary: bool) {
        self.nobody(i, word);
        self.joined_by_hyphens(i, word);
        self.misspelled(i, word, lex, dictionary);
        if !self.at(i).is_some_and(|t| t.plain()) {
            return;
        }
        self.after_avoir_or_etre(i, word, lex);
        match word {
            // `elle est venue toute seul`.
            "seul" if self.before_is(i, &["toute"]) => self.mark(i, i, "Accord", &["seule"]),
            "tout" if self.next_is(i, &["seule"]) => self.mark(i, i, "Accord", &["toute"]),
            // `a travers la rue`, `a cause de toi`.
            "a" if !self
                .before(i)
                .is_some_and(|b| b.is(SUBJECTS) || b.is(&["qui", "y", "n", "l", "en", "ça", "cela", "m", "t", "lui", "nous", "vous", "leur"])) =>
            {
                let of = self.next_is(i, &["cause", "partir", "propos", "condition", "côté"])
                    && self.next_is(i + 1, &["de", "du", "des", "d", "que", "qu"]);
                let whole = self.next_is(i, &["travers"]) || (self.next_is(i, &["peu"]) && self.next_is(i + 1, &["près"]));
                if of || whole {
                    self.mark(i, i, "Préposition", &["à"]);
                }
            }
            _ => {}
        }
        self.wished(i, word, lex, dictionary);
        if dictionary {
            self.after_a_noun(i, word, lex);
            self.past_and_infinitive(i, word, lex);
            self.after_have(i, word, lex);
            self.chosen_ones(i, word, lex);
        }
    }

    /// Words whose usual misspelling is further from them than from another word (`malgrès`), and
    /// `peut-tu`, `en vacance`, `du bon travaille`.
    fn misspelled(&mut self, i: usize, word: &str, lex: &Lexicon, dictionary: bool) {
        if word == "es-ce" {
            self.mark(i, i, "Homophones « es » et « est »", &["est-ce"]);
        } else if word == "assit"
            && self.before_is(i, &["est", "suis", "es", "était", "étais", "reste", "restes", "resté", "rester", "restait", "restais", "être"])
        {
            self.mark(i, i, "Participe passé", &["assis"]);
        } else if word == "c"
            && self.before_is(i, &["ne"])
            && !self.before_is(i - 1, &["je"])
            && self.next(i).is_some_and(|n| n.joined && n.is(&["est", "était", "étaient", "étais"]))
        {
            // `on ne c'était pas vu`; `je ne c'est pas` is `je ne sais pas`.
            let fix = format!("s’{}", self.next(i).map_or("", |n| n.lower.as_str()));
            self.mark(i, i + 1, "Homophones « c’ » et « s’ »", &[&fix]);
        } else if word == "ont"
            && self.before_is(i, &["qu", "que", "si", "quand", "comme"])
            && (self.next_is(i, &["ne", "me", "te", "se"])
                || self.next_is(i, &["le", "la", "les", "lui", "y"])
                    && self.next_is(
                        i + 1,
                        &[
                            "dit", "fait", "voit", "sait", "veut", "peut", "croit", "pense", "trouve", "prend", "met", "aime", "va", "verra",
                            "appelle",
                        ],
                    ))
        {
            self.mark(i, i, "Homophones « ont » et « on »", &["on"]);
        } else if word == "peut"
            // `la vitamine A peut être toxique`.
            && self.before(i).is_some_and(|b| b.text == b.lower)
            && self.next_is(i, &["être"])
            && self.before_is(
                i,
                &["est", "sont", "vient", "viens", "était", "sera", "a", "ai", "ont", "va", "vais", "suis", "es", "as", "avons", "faut", "fait"],
            )
        {
            // `le problème vient peut être de là`: `peut` has no subject.
            self.mark(i, i + 1, "Adverbe", &["peut-être"]);
        } else if word == "du"
            && self.before(i).is_some_and(|h| h.is(HAVE))
            && self.next_is(
                i,
                &[
                    "bien", "mal", "encore", "aussi", "déjà", "tout", "vite", "beaucoup", "se", "me", "te", "s", "m", "t", "le", "la", "les", "y",
                    "en",
                ],
            )
            && self
                .next(i + 1)
                .is_some_and(|v| v.plain() && ["er", "ir", "re"].iter().any(|e| v.lower.ends_with(e)) && gender::of(&v.lower, lex).is_none())
        {
            // `il a du bien dormir`.
            self.mark(i, i, "Participe passé du verbe « devoir »", &["dû"]);
        } else if dictionary
            && let Some((_, right)) = COLOURS.iter().find(|(from, _)| *from == word)
            && self.at(i).is_some_and(|t| t.text == t.lower)
            && self.next(i).is_none_or(|n| n.is(&["et", "ou", "qui", "que", "avec", "dans", "pour", "sur", "à", "est", "a", "en"]))
            && self.before(i).is_some_and(|n| n.plain() && gender::of(&n.lower, lex) == Some(gender::Gender::Feminine))
            && self.before_is(i - 1, &["la", "une", "cette", "ma", "ta", "sa", "notre", "votre"])
        {
            // `une robe vert et un chapeau`; `une robe vert clair` is right, and so is `une robe vert
            // et blanc`, of one thing in both colours.
            let colour = |at: usize| self.at(at).and_then(|t| COLOURS.iter().find(|(from, _)| *from == t.lower));
            let second = self.next(i).and_then(|_| colour(i + 2)).filter(|_| self.next(i + 1).is_some());
            if second.is_some() && self.next_is(i, &["et"]) {
                return;
            }
            self.mark(i, i, "Accord de l’adjectif", &[right]);
            // `une robe vert ou blanc`: each may be the colour of the whole.
            if let Some((_, right)) = second.filter(|_| self.next_is(i, &["ou"])) {
                self.mark(i + 2, i + 2, "Accord de l’adjectif", &[right]);
            }
        } else if word == "vacance" && self.before_is(i, &["en"]) {
            self.mark(i, i, "Pluriel attendu", &["vacances"]);
        } else if word == "travaille"
            && self.before_is(i, &["bon", "beau", "mauvais", "gros", "excellent", "super", "petit", "vrai", "nouveau", "dur"])
            && self.before_is(i - 1, &["du", "un", "le", "de", "ce", "mon", "ton", "son", "votre", "notre"])
        {
            self.mark(i, i, "Nom attendu", &["travail"]);
        } else if let Some(verb) = word.strip_suffix("-tu") {
            if let Some((_, right)) = ASKED.iter().find(|(from, _)| *from == verb) {
                self.mark(i, i, "Accord du verbe avec son sujet", &[&format!("{right}-tu")]);
            } else if dictionary && lex.root(verb, &["e"]).is_some() {
                // `parle-tu`.
                self.mark(i, i, "Accord du verbe avec son sujet", &[&format!("{verb}s-tu")]);
            }
        } else if dictionary
            && let Some((_, right)) = MISSPELLED.iter().find(|(from, _)| *from == word)
            && !lex.0.check(word)
            // `Jaime`, `CEST`: a name or an hour.
            && self.at(i).is_some_and(|t| t.text == t.lower || self.starts_sentence(i) && word != "jaime" && !t.text.chars().nth(1).is_some_and(char::is_uppercase))
        {
            self.mark(i, i, "Orthographe", &[right]);
        }
    }

    /// `Personne m'a dit`, `rien est prêt`: `ne` belongs there.
    fn nobody(&mut self, i: usize, word: &str) {
        if !matches!(word, "personne" | "rien") || !(self.starts_sentence(i) || self.before_is(i, OPENERS) || self.before_is(i, &["et"])) {
            return;
        }
        // `je n'en ai donc rien fait`.
        if self.back(i).take(5).any(|(_, t)| t.is(&["ne", "n"])) {
            return;
        }
        let Some(next) = self.next(i).filter(|n| n.text == n.lower).map(|n| n.lower.clone()) else { return };
        let verb = |t: &super::Token| {
            t.is(&[
                "a", "est", "était", "avait", "sera", "aura", "va", "vient", "veut", "peut", "sait", "doit", "fait", "comprend", "aime", "voit",
                "marche", "change", "changera", "bouge", "répond", "viendra", "pourra", "pouvait", "voulait", "savait",
            ])
        };
        let hugged = matches!(next.as_str(), "m" | "t" | "me" | "te" | "nous" | "vous" | "y");
        let said = if hugged { self.next(i + 1).is_some_and(verb) } else { self.next(i).is_some_and(verb) };
        // `rien a faire` lacks an accent, not `ne`; `rien est possible` may be a title.
        let to_do = next == "a" && self.next(i + 1).is_some_and(|n| ["er", "ir", "re"].iter().any(|e| n.lower.ends_with(e)));
        if !said || to_do {
            return;
        }
        if matches!(next.as_str(), "a" | "est" | "était" | "avait" | "aura" | "aime" | "y") {
            self.mark(i, i + 1, "Négation incomplète", &[&format!("{word} n’{next}")]);
        } else {
            self.mark(i, i, "Négation incomplète", &[&format!("{word} ne")]);
        }
    }

    /// `ci joint`, `rendez vous`, `toi même`.
    fn joined_by_hyphens(&mut self, i: usize, word: &str) {
        match word {
            "ci" | "si" if self.next(i).is_some_and(|n| n.is(&["joint", "jointe", "joints", "jointes"])) => {
                let fix = format!("ci-{}", self.at(i + 1).map_or("", |n| n.lower.as_str()));
                self.mark(i, i + 1, "Trait d’union", &[&fix]);
            }
            "ci" if self.next(i).is_some_and(|n| n.is(&["dessous", "dessus", "après", "contre"])) => {
                let fix = format!("ci-{}", self.at(i + 1).map_or("", |n| n.lower.as_str()));
                self.mark(i, i + 1, "Trait d’union", &[&fix]);
            }
            "rendez"
                if self.next_is(i, &["vous"])
                    && self.before_is(
                        i,
                        &["un", "le", "mon", "ton", "son", "notre", "votre", "de", "ce", "au", "du", "prendre", "les", "des", "mes"],
                    ) =>
            {
                self.mark(i, i + 1, "Trait d’union", &["rendez-vous"]);
            }
            "après"
                if self.next_is(i, &["midi"])
                    && self.before_is(
                        i,
                        &[
                            "cet", "cette", "l", "un", "une", "demain", "hier", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi",
                            "dimanche", "bon", "bonne", "d",
                        ],
                    ) =>
            {
                self.mark(i, i + 1, "Trait d’union", &["après-midi"]);
            }
            // `demande à tes parents toi même.`, at the end of what is said: `chez toi même s'il pleut`.
            "même" | "mêmes" if self.next(i).is_none() && !self.before_is(i.saturating_sub(1), &["chez", "à", "pour", "avec", "sans"]) => {
                let Some(who) = self.before(i).filter(|w| w.is(&["moi", "toi", "lui", "elle", "eux", "elles", "nous"])).map(|w| w.lower.clone())
                else {
                    return;
                };
                let many = matches!(who.as_str(), "eux" | "elles" | "nous");
                self.mark(i - 1, i, "Trait d’union", &[&format!("{who}-même{}", if many { "s" } else { "" })]);
            }
            _ => {}
        }
    }

    /// `ils ont construis`, `il est sortit`.
    fn after_avoir_or_etre(&mut self, i: usize, word: &str, lex: &Lexicon) {
        let mut k = i;
        while k > 0 && i - k < 3 && self.before_is(k, ADVERBS) {
            k -= 1;
        }
        if BUILT.contains(&word) {
            let base = format!("{}t", word.strip_suffix('s').unwrap_or(word));
            if self.behind_auxiliary(k) {
                // `je les ai conduis`: with the object before it, or as it is.
                self.past_participle(i, &base, lex);
                self.mark(i, i, "Participe passé", &[&base]);
            } else if self.before_is(k, &["été"]) && k >= 2 {
                self.agrees_with_subject(i, k - 2, &base, self.before_is(k - 1, &["ont", "avaient", "auront", "auraient"]), lex);
            } else if self.before_is(k, &["est", "était", "être"]) {
                self.agrees_with_subject(i, k - 1, &base, false, lex);
            }
        }
        if matches!(word, "sortit" | "partit" | "repartit") {
            let many = self.before_is(k, &["sont", "étaient", "sommes", "étions", "seront"]);
            if many || self.before_is(k, &["est", "suis", "es", "était", "étais", "êtes", "être"]) {
                self.agrees_with_subject(i, k - 1, word.strip_suffix('t').unwrap_or(word), many, lex);
            }
        }
    }

    /// Mark the participle at `i` with the form of `base` that agrees with the subject before the
    /// auxiliary at `be`. Unless a pronoun tells the gender, the other form is offered too: the noun
    /// next to the verb may not be its subject (`la fin du film`).
    fn agrees_with_subject(&mut self, i: usize, be: usize, base: &str, many: bool, lex: &Lexicon) {
        let mut s = be;
        while s > 0 && be - s < 2 && self.before_is(s, &["ne", "n", "y", "en"]) {
            s -= 1;
        }
        let subject = self.before(s).map_or("", |t| t.lower.as_str());
        let one = lex.singular(subject).unwrap_or(subject);
        let feminine = matches!(subject, "elle" | "elles") || gender::of(one, lex) == Some(gender::Gender::Feminine);
        let form = |feminine: bool| format!("{base}{}{}", if feminine { "e" } else { "" }, if many { "s" } else { "" });
        let (first, other) = (form(feminine), form(!feminine));
        let fixes: &[&str] = if matches!(subject, "il" | "ils" | "elle" | "elles") { &[&first] } else { &[&first, &other] };
        self.mark(i, i, "Participe passé après « être »", fixes);
    }

    /// `il faut absolument que tu vois`, `il faut que vous venez`: what `mood` leaves.
    fn wished(&mut self, i: usize, word: &str, lex: &Lexicon, dictionary: bool) {
        if !matches!(word, "je" | "j" | "tu" | "il" | "elle" | "on" | "nous" | "vous") || !self.before_is(i, &["que", "qu"]) {
            return;
        }
        let Some(mut k) = i.checked_sub(2).filter(|_| self.before(i - 1).is_some()) else { return };
        let mut adverb = false;
        while k > 0
            && self.at(k).is_some_and(|t| t.is(&["absolument", "vraiment", "aussi", "donc", "surtout", "encore", "bien", "juste", "également"]))
        {
            adverb = true;
            k -= 1;
        }
        let asks = self.at(k).is_some_and(|t| t.is(&["faut", "faudrait", "fallait", "faudra"]))
            || (self.at(k).is_some_and(|t| t.is(&["ce"])) && self.before_is(k, &["à"]) && self.before_is(k - 1, &["jusqu"]))
            || self.at(k).is_some_and(|t| t.is(&["avant", "pour", "sans", "afin"])) && !adverb
            || (self.at(k).is_some_and(|t| t.is(&["veux", "voudrais", "aimerais"])) && self.before_is(k, &["je", "j"]));
        // `je suis content que tu viens`, `c'est dommage que tu pars`; not `si content qu'il rit`.
        let moved = self.at(k).is_some_and(|t| t.is(MOVED))
            && self.before(k).is_some_and(|b| {
                b.is(&[
                    "suis", "es", "est", "sommes", "êtes", "sont", "étais", "était", "serais", "serait", "très", "trop", "vraiment", "pas", "bien",
                    "ai", "a", "as", "avais", "avait",
                ])
            })
            && !adverb;
        let asks = asks || moved;
        // `ce qu'il faut que je …`: still the same.
        let Some(v) = self.verb_of(i).filter(|_| asks) else { return };
        let Some(verb) = self.at(v).map(|t| t.lower.clone()) else { return };
        if matches!(word, "nous" | "vous") {
            if let Some((_, fix)) = WE_SUBJUNCTIVE.iter().find(|(from, _)| *from == verb) {
                self.mark(v, v, "Subjonctif attendu", &[fix]);
            } else if dictionary && let Some(root) = lex.root(&verb, &[if word == "nous" { "ons" } else { "ez" }]).filter(|r| !r.ends_with('i')) {
                let fix = format!("{root}{}", if word == "nous" { "ions" } else { "iez" });
                self.mark(v, v, "Subjonctif attendu", &[&fix]);
            }
            return;
        }
        let person = match word {
            "je" | "j" => 0,
            "tu" => 1,
            _ => 2,
        };
        if let Some((_, forms)) = super::phrases::SUBJUNCTIVE.iter().find(|(from, _)| from.contains(&verb.as_str()))
            && let Some(form) = forms.get(person)
            && *form != verb
        {
            self.mark(v, v, "Subjonctif attendu", &[form]);
        }
    }

    /// `ma sœur attends un bébé`, `cette robe te vas bien`, `mon père travail dans une usine`.
    fn after_a_noun(&mut self, i: usize, word: &str, lex: &Lexicon) {
        let second =
            OF_YOU.contains(&word) || lex.root(word, &["es"]).is_some_and(|r| !lex.nominal(&format!("{r}e")) && !lex.0.is_entry(&format!("{r}é")));
        let works = word == "travail" && self.next_is(i, &["dans", "chez", "beaucoup", "trop", "dur", "depuis", "à", "comme"]);
        if !second && !works {
            return;
        }
        let mut k = i;
        while k > 0 && i - k < 3 && self.before(k).is_some_and(|t| t.is(CLITICS)) {
            k -= 1;
        }
        let Some(noun) = self.before(k).filter(|n| n.plain() && !n.is(COLLECTIVE) && !n.is(NOT_A_NOUN) && !n.is(WHEN) && !n.is(NUMBERS)) else {
            return;
        };
        // `un pont en bois du village`, `le célèbre as Jean Navarre`: also nouns.
        let also_noun = match word {
            "bois" => !self.next_is(i, &["du", "trop", "beaucoup", "un"]),
            "as" => !self.next_is(
                i,
                &["pas", "un", "une", "le", "la", "les", "des", "du", "raison", "tort", "besoin", "peur", "faim", "mal", "été", "eu", "fait", "dit"],
            ),
            _ => false,
        };
        if matches!(word, "bois" | "as") && (gender::of(&noun.lower, lex).is_none() || self.before_is(i, &["en"])) || (also_noun && k == i) {
            return;
        }
        if noun.is(&["même", "seul", "seule"]) || !(lex.nominal(&noun.lower) || gender::of(&noun.lower, lex).is_some()) || k < 2 {
            return;
        }
        if !self.before(k - 1).is_some_and(|d| d.is(ONE)) {
            return;
        }
        // The determiner opens the clause, so the noun is its subject.
        if !self.starts_sentence(k - 2) && !self.before_is(k - 2, OPENERS) && !self.introduced(k - 2) {
            return;
        }
        if works {
            self.mark(i, i, "Accord du verbe avec son sujet", &["travaille"]);
        } else if let Some(fix) = agree(word, Person::Third, Some(lex)) {
            self.mark(i, i, "Accord du verbe avec son sujet", &[&fix]);
        }
    }

    /// Whether token `i` comes after the comma of a complement that opens the sentence (`malgré la
    /// pluie, ma sœur …`).
    fn introduced(&self, i: usize) -> bool {
        const LEADS: &[&str] = &[
            "malgré",
            "depuis",
            "pendant",
            "hier",
            "aujourd",
            "aujourd'hui",
            "aujourd’hui",
            "demain",
            "ce",
            "cet",
            "cette",
            "chaque",
            "après",
            "avant",
            "dans",
            "en",
            "au",
            "à",
            "quand",
            "si",
            "parfois",
            "souvent",
            "maintenant",
            "alors",
            "ensuite",
            "heureusement",
            "d",
            "pour",
            "sur",
            "chez",
            "comme",
            "bref",
            "oui",
            "non",
            "désolé",
            "bonjour",
        ];
        let comma = self.at(i).filter(|t| !t.follows).and_then(|t| self.text.get(..t.start)).is_some_and(|b| b.trim_end().ends_with(','));
        comma && self.near(i).last().is_some_and(|(first, t)| t.is(LEADS) && self.back(first).next().is_none())
    }

    /// `les photos que tu as prise`.
    fn chosen_ones(&mut self, i: usize, word: &str, lex: &Lexicon) {
        const TAKEN: &[&str] = &[
            "prise", "mise", "faite", "vue", "reçue", "lue", "écrite", "dite", "ouverte", "apprise", "comprise", "vendue", "perdue", "offerte",
            "choisie",
        ];
        if !(TAKEN.contains(&word) || lex.root(word, &["ée"]).is_some()) || !self.before(i).is_some_and(|h| h.is(HAVE)) {
            return;
        }
        let Some(s) = i.checked_sub(2) else { return };
        if self.before_is(i - 1, SUBJECTS)
            && self.before_is(s, &["que", "qu"])
            && self.before(s - 1).is_some_and(|n| lex.singular(&n.lower).is_some_and(|one| gender::of(one, lex) != Some(gender::Gender::Masculine)))
            && s >= 3
            && self.before_is(s - 2, &["les", "des", "ces", "mes", "tes", "ses", "nos", "vos", "leurs"])
        {
            self.mark(i, i, "Accord du participe passé", &[&format!("{word}s")]);
        }
    }

    /// `ils ont beaucoup manger`, `quelqu'un à sonner à la porte`: an infinitive for a participle.
    fn after_have(&mut self, i: usize, word: &str, lex: &Lexicon) {
        let Some(root) = lex.root(word, &["er"]).filter(|_| gender::of(word, lex).is_none()) else { return };
        if self.before_is(i, &["à"]) && self.before_is(i - 1, &["un"]) && self.before_is(i.saturating_sub(2), &["quelqu"]) {
            if self.starts_sentence(i.saturating_sub(3)) && self.next(i).is_some() {
                self.mark(i - 1, i, "Participe passé après « avoir »", &[&format!("a {root}é")]);
            }
            return;
        }
        let mut k = i;
        while k > 0
            && i - k < 3
            && self.before_is(k, &["beaucoup", "bien", "trop", "déjà", "encore", "toujours", "vraiment", "souvent", "mal", "pas", "enfin"])
        {
            k -= 1;
        }
        if k < i && self.before_is(k, &["ont", "avons", "avez", "avaient", "avions", "aviez"]) {
            let fix = format!("{root}é");
            self.mark(i, i, "Participe passé après « avoir »", &[&fix]);
        }
    }

    /// `d'y allé`, `nous n'avions pas pensés`, `l'intérêt que vous portés`.
    fn past_and_infinitive(&mut self, i: usize, word: &str, lex: &Lexicon) {
        if let Some(root) = lex.root(word, &["é"]) {
            let y = self.before_is(i, &["y", "en"]) && self.before_is(i - 1, &["d", "de", "pour", "sans"]);
            if y {
                let fix = format!("{root}er");
                self.mark(i, i, "Infinitif attendu", &[&fix]);
                return;
            }
        }
        if let Some(root) = lex.root(word, &["é", "és"])
            && self.before_is(i, &["vous"])
            && self.before_is(i - 1, &["que", "quand", "si", "comme", "où"])
            && self.next(i).is_none_or(|n| n.is(&["à", "le", "la", "les", "un", "une", "des", "de", "dans", "pour", "en", "sur"]))
        {
            let fix = format!("{root}ez");
            self.mark(i, i, "Accord du verbe avec son sujet", &[&fix]);
            return;
        }
        // Nothing comes before `avoir` that the participle could agree with.
        let Some(root) = lex.root(word, &["és", "ées", "ée"]).filter(|_| !lex.0.is_entry(word)) else { return };
        let mut k = i;
        while k > 0 && i - k < 3 && self.before_is(k, ADVERBS) {
            k -= 1;
        }
        let Some(have) = k.checked_sub(1).filter(|h| self.at(k).is_some_and(|t| t.follows) && self.at(*h).is_some_and(|t| t.is(HAVE))) else {
            return;
        };
        let s = if self.before_is(have, &["n"]) { have - 1 } else { have };
        let subject = self.before(s).is_some_and(|t| t.is(SUBJECTS) || t.is(&["nous", "vous"]));
        let ours = !self.before_is(s, &["nous", "vous"]) || self.at(have).is_some_and(|h| h.is(&["avons", "avez", "avions", "aviez"]));
        let before = s >= 2 && self.before_is(s - 1, &["que", "qu", "nous", "vous", "les"]);
        let asked = self.back(have).take(12).any(|(_, t)| {
            t.is(&["que", "qu", "quel", "quelle", "quels", "quelles", "combien", "les", "en"])
                || t.lower.starts_with("lequel")
                || t.lower.starts_with("lesq")
        });
        if subject && ours && !before && !asked {
            let fix = format!("{root}é");
            self.mark(i, i, "Participe passé invariable", &[&fix]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{found, one, quiet};

    #[test]
    fn a_verb_agrees_with_the_noun_before_it() {
        one("Ma sœur attends un bébé.", "attends", "attend");
        one("Cette robe te vas très bien.", "vas", "va");
        one("Je crois que ma mère attends dehors.", "attends", "attend");
        one("Mon père travail dans une usine.", "travail", "travaille");
        one("Ma fille travailles beaucoup.", "travailles", "travaille");
        quiet(&[
            "Le soir prends un café.",
            "Un contrat de travail dans une usine.",
            "La porte de la maison est ouverte.",
            "Le dossier que tu veux est là.",
            "Avec mon frère vas-y doucement.",
            "Ta veste, prends la bleue.",
        ]);
    }

    #[test]
    fn nobody_and_nothing_take_ne() {
        one("Personne m'a dit la vérité.", "Personne", "Personne ne");
        one("Rien est prêt.", "Rien est", "Rien n’est");
        quiet(&["Personne ne m'a dit la vérité.", "Rien n'est prêt.", "Personne d'autre ne vient.", "Il n'y a personne à la maison."]);
    }

    #[test]
    fn hyphens_join_common_words() {
        one("Vous trouverez si joint mon CV.", "si joint", "ci-joint");
        one("Voir la liste ci dessous.", "ci dessous", "ci-dessous");
        one("J'ai pris un rendez vous.", "rendez vous", "rendez-vous");
        one("Tu peux le faire toi même.", "toi même", "toi-même");
        quiet(&["Rendez vous compte.", "Je reste chez toi même s'il pleut.", "Il est venu après midi."]);
    }

    #[test]
    fn participles_and_infinitives_past_other_words() {
        one("J'ai envie d'y mangé.", "mangé", "manger");
        one("Nous n'avions pas mangés.", "mangés", "mangé");
        one("Ils ont construis une école.", "construis", "construit");
        one("Il est sortit hier.", "sortit", "sorti");
        one("Elle est sortit hier.", "sortit", "sortie");
        one("Elles sont déjà partit.", "partit", "parties");
        one("Elle n'est pas sortit.", "sortit", "sortie");
        one("Paul est sortit hier.", "sortit", "sorti");
        one("La maison est construis.", "construis", "construite");
        one("Les maisons ont été construis hier.", "construis", "construites");
        one("Je les ai conduis hier.", "conduis", "conduits");
        one("La maison que tu as construis.", "construis", "construite");
        one("Les maisons que tu as construit.", "construit", "construites");
        one("L'intérêt que vous portés à ce projet.", "portés", "portez");
        one("Elle est venue toute seul.", "seul", "seule");
        quiet(&[
            "Les pommes que nous avons mangées étaient bonnes.",
            "Il nous a invités.",
            "Quelles photos as-tu préférées ?",
            "Il sortit de la maison.",
            "Je vous ai invités hier.",
        ]);
    }

    #[test]
    fn a_wish_takes_the_subjunctive_past_an_adverb() {
        one("Il faut absolument que tu vois ce film.", "vois", "voies");
        one("Il faut que vous venez.", "venez", "veniez");
        one("Il faut que vous mangez.", "mangez", "mangiez");
        quiet(&["Il faut que vous veniez.", "Je crois que vous venez demain.", "Il faut aussi que tu saches."]);
    }

    #[test]
    fn words_with_a_second_reading_are_left_alone() {
        quiet(&[
            "Google a moins de clients.",
            "Lundi a toujours été calme.",
            "On utilise pour ce faire un outil.",
            "La « charte » des enfants est belle.",
            "C'est la numéro 1 du club.",
            "Il finit par la baiser.",
            "Il est à la une côté sport.",
            "Avant tout les enfants jouent.",
            "C'est le toit, quant à lui porté haut.",
            "Il les veut portés.",
            "Il semble de plus en plus aimer la rue.",
            "Il vient de plus en plus manger ici.",
            "Ma médecin est là.",
            "Une maire est venue.",
            "Il exprime sa ' tristesse '.",
        ]);
    }

    #[test]
    fn sound_sentences_that_looked_wrong() {
        quiet(&[
            "Pour ce faire, il faut du temps.",
            "Il exprime sa « tristesse » ce soir.",
            "La ministre est là. La juge est venue. Ma professeur est malade.",
            "Trente et une personnes sont là.",
            "Le conte, lui, peut être un poème.",
            "Le « mot » peut être long.",
            "Ils sont très bon marché.",
            "Il est officier.",
            "On y compte pas moins de dix villages.",
            "En 1485, prend le titre de duc.",
            "Je n'ai donc rien fait.",
            "Avant tout les enfants mangent.",
            "Le forgeron et de vrais forgerons.",
            "La première et la troisième conditions sont là.",
            "Une leçon à apprendre.",
        ]);
        one("Le chat à mangé dans la maison.", "à", "a");
        one("Le chat qui à mangé dans la maison.", "à", "a");
        one("J'ai une pomme à mangé pour toi.", "mangé", "manger");
        one("Il a du bien dormir.", "du", "dû");
        one("La maison vert est là.", "vert", "verte");
        one("Une maison vert et un avion.", "vert", "verte");
        assert_eq!(found("Une maison bleu ou blanc.").len(), 2);
        quiet(&["Une maison bleu et blanc.", "Une image noir et blanc."]);
        one("Je ne c'est pas.", "c'est", "sais");
        one("On ne c'était pas vu.", "c'était", "s’était");
        one("Il viendrai.", "viendrai", "viendrait");
        one("Il viendrai demain.", "viendrai", "viendra");
        one("Il viendrai chez nous demain.", "viendrai", "viendra");
        quiet(&["La maison vert clair est là.", "Il a du pain.", "Il y a du bien à dire."]);
        one("Quand il mange, ma mère attends dehors.", "attends", "attend");
        one("Les chats ont beaucoup manger hier.", "manger", "mangé");
        one("Quelqu'un à manger la pomme.", "à manger", "a mangé");
        one("Je lui est parlé.", "est", "ai");
        quiet(&["J'ai quelqu'un à manger.", "Il est là, la pomme mange.", "Ils ont à manger."]);
        one("Es-ce que tu manges ?", "Es-ce", "Est-ce");
        one("Il n'est pas là, qu'ont le dit.", "ont", "on");
        one("Il est peut être là.", "peut être", "peut-être");
        quiet(&["Cela ne peut être vrai.", "Ce qu'ont les enfants."]);
        one("Peut-tu manger ?", "Peut-tu", "Peux-tu");
        one("Il part en vacance.", "vacance", "vacances");
        one("Je suis contente que tu vient.", "vient", "viennes");
        quiet(&["Il est si content qu'il est venu.", "Peux-tu manger ?", "La vacance du poste."]);
        one("Les enfants jouent dans la cours.", "cours", "cour");
        one("C'est un chat, peut être un chien.", "peut être", "peut-être");
    }
}
