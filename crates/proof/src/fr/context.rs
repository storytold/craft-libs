//! French checks that read the words around a word: homophones (`il à`, `ils on`, `sa va`), the
//! ending of a verb after its subject (`ils mange`, `les enfants mange`), infinitive or participle
//! (`j'ai manger`, `pour mangé`), and the number and gender of a determiner and its noun
//! (`les enfant`, `un maison`).
//!
//! Every rule is written for this crate from ordinary school grammar. They stay quiet when the
//! words allow a correct reading: a missed mistake costs less than a mark on correct text.
//!
//! The homophone and irregular-verb rules read closed lists. The others need the installed French
//! dictionary, and say nothing without one: a word is a verb in `-er` when the dictionary has both
//! its infinitive and its `-iez` form (`manger`, `mangiez`; not `danger`), and a noun or adjective
//! when it is a dictionary entry with an `-s` form. The dictionary has no genders: those of common
//! nouns are in [`super::gender`].

mod phrases;
mod usual;

use super::ELISIONS;
use super::gender::{self, Gender};
use super::grammar::{issue, quoted};
use super::verbs::{Person, agree};
use crate::affix::{AffixDict, capitalize};
use crate::{Issue, words};

/// A word of the text, with an elided word before it split off (`qu'il` is `qu` and `il`).
struct Token<'a> {
    start: usize,
    end: usize,
    text: &'a str,
    /// Lower case.
    lower: String,
    /// Written against the token before it, after an apostrophe.
    joined: bool,
    /// Only spaces (or an apostrophe) come between it and the token before.
    follows: bool,
}

impl Token<'_> {
    fn is(&self, list: &[&str]) -> bool {
        list.contains(&self.lower.as_str())
    }

    /// Written in lower case: not a name, a title or an abbreviation.
    fn plain(&self) -> bool {
        self.text == self.lower && self.text.chars().all(char::is_alphabetic)
    }
}

fn tokens(text: &str) -> Vec<Token<'_>> {
    let mut out: Vec<Token> = Vec::new();
    let mut previous_end = None;
    for (a, b) in words(text) {
        let gap = previous_end.and_then(|p| text.get(p..a));
        let follows = gap.is_some_and(|g| !g.is_empty() && g.chars().all(|c| matches!(c, ' ' | '\u{A0}' | '\u{202F}')));
        previous_end = Some(b);
        let Some(word) = text.get(a..b) else { continue };
        let mut start = a;
        let mut rest = word;
        let mut joined = false;
        while let Some(at) = rest.find(['\'', '’']) {
            let (Some(head), Some(tail)) = (rest.get(..at), rest.get(at..)) else { break };
            let mark = tail.chars().next().map_or(0, char::len_utf8);
            let Some(tail) = tail.get(mark..) else { break };
            let lower = head.to_lowercase();
            if tail.is_empty() || !ELISIONS.contains(&lower.as_str()) {
                break;
            }
            out.push(Token { start, end: start + at, text: head, lower, joined, follows: joined || follows });
            start += at + mark;
            rest = tail;
            joined = true;
        }
        out.push(Token { start, end: b, text: rest, lower: rest.to_lowercase(), joined, follows: joined || follows });
    }
    out
}

const SUBJECTS: &[&str] = &["je", "j", "tu", "il", "elle", "on", "ils", "elles"];
/// Words that stand between a subject and its verb.
const CLITICS: &[&str] = &["ne", "n", "me", "m", "te", "t", "se", "s", "le", "la", "les", "l", "lui", "leur", "nous", "vous", "y", "en"];
/// Adverbs that stand between an auxiliary and its participle.
const ADVERBS: &[&str] = &[
    "pas", "plus", "jamais", "rien", "déjà", "bien", "mal", "tout", "tous", "toutes", "toujours", "encore", "trop", "beaucoup", "vraiment",
    "souvent", "très", "aussi", "enfin", "presque",
];
/// Words that set a sentence in the future (`il viendrai demain`).
const LATER: &[&str] = &["demain", "bientôt", "quand", "prochain", "prochaine"];
/// Words after which a clause starts, so `elle` or `elles` is its subject (not `pour elle`).
const CLAUSE_OPENERS: &[&str] = &["que", "qu", "si", "s", "quand", "lorsqu", "puisqu", "quoiqu", "car", "mais", "donc", "où", "dont"];
/// Words before `tu` that make it the participle of `taire` (`il s'est tu`).
const BEFORE_PARTICIPLE_TU: &[&str] = &["est", "es", "suis", "a", "ai", "as", "ont", "sont", "était", "avait", "être", "fut", "sera"];

/// Plural verbs before which `il` or `elle` is likelier the slip than the verb (`il ont`).
const PLURAL_VERBS: &[&str] = &["ont", "sont", "vont", "font", "peuvent", "veulent", "doivent", "étaient", "avaient"];
/// Singular verbs that are no noun or adjective, so a plural noun before one is its subject.
const SINGULAR_VERBS: &[&str] = &["est", "a", "va", "peut", "veut", "doit", "sait", "vient", "met", "voit", "était", "avait", "sera", "aura"];
/// Words before `prêt à`, not `près` (`je suis près à partir`; `à peu près à midi` is right).
const BEFORE_READY: &[&str] = &["suis", "es", "est", "sommes", "êtes", "sont", "était", "étaient", "sera", "seront"];
/// Nouns that are also verb forms, so `le` or `la` before one may be a pronoun (`ce qui la fait
/// rire`, `il la lit`).
const NOUNS_AND_VERBS: &[&str] =
    &["fait", "lit", "vit", "mort", "sort", "sent", "part", "dit", "court", "baiser", "rire", "dîner", "souper", "déjeuner", "goûter"];
/// Nouns of quantity: the verb may agree with what they count (`la plupart sont là`).
const COLLECTIVE: &[&str] = &[
    "plupart",
    "majorité",
    "minorité",
    "moitié",
    "dizaine",
    "douzaine",
    "quinzaine",
    "vingtaine",
    "trentaine",
    "centaine",
    "millier",
    "million",
    "milliard",
    "nombre",
    "foule",
    "multitude",
    "ensemble",
    "série",
    "partie",
    "quantité",
    "totalité",
    "infinité",
    "poignée",
    "tiers",
    "quart",
    "reste",
    "groupe",
    "couple",
    "paire",
    "tas",
    "masse",
    "nuée",
    "variété",
    "sorte",
    "espèce",
    "type",
    "genre",
    "peu",
];
/// Forms of `être` and the number they are for.
const BEING: &[(&str, bool)] =
    &[("est", false), ("était", false), ("sera", false), ("serait", false), ("sont", true), ("étaient", true), ("seront", true), ("seraient", true)];

/// Verbs followed by an infinitive (`je vais manger`).
const MODALS: &[&str] = &[
    "vais", "vas", "va", "allons", "allez", "vont", "peux", "peut", "pouvons", "pouvez", "peuvent", "pouvait", "pourrait", "pourra", "veux", "veut",
    "voulons", "voulez", "veulent", "voulait", "voudrais", "voudrait", "dois", "doit", "devons", "devez", "doivent", "devait", "devrait", "devra",
    "faut", "fallait", "faudra", "faudrait",
];
/// Words followed by `à` and an infinitive (`il commence à pleuvoir`).
const BEFORE_A: &[&str] = &[
    "commence",
    "commencé",
    "commencer",
    "commencent",
    "commençait",
    "continue",
    "continué",
    "continuer",
    "continuent",
    "réussi",
    "réussit",
    "réussir",
    "arrive",
    "arrivé",
    "arriver",
    "aide",
    "aidé",
    "aider",
    "apprend",
    "appris",
    "apprendre",
    "cherche",
    "cherché",
    "chercher",
    "hésite",
    "hésité",
    "hésiter",
    "reste",
    "prêt",
    "prête",
    "prêts",
    "prêtes",
    "facile",
    "faciles",
    "difficile",
    "difficiles",
    "quelque",
    "chose",
    "rien",
    "beaucoup",
    "mal",
    "invite",
    "invité",
    "inviter",
    "habitué",
    "habituée",
    "décidé",
    "obligé",
    "tendance",
];
/// Words followed by `de` and an infinitive (`avant de manger`).
const BEFORE_DE: &[&str] = &[
    "afin",
    "avant",
    "décide",
    "décidé",
    "décider",
    "décidons",
    "essaie",
    "essaye",
    "essayé",
    "essayer",
    "essayons",
    "arrête",
    "arrêté",
    "arrêter",
    "envie",
    "besoin",
    "peur",
    "permet",
    "permis",
    "permettre",
    "oublie",
    "oublié",
    "oublier",
    "évite",
    "évité",
    "éviter",
    "propose",
    "proposé",
    "proposer",
    "refuse",
    "refusé",
    "refuser",
    "risque",
    "risqué",
    "accepte",
    "accepté",
    "accepter",
    "empêche",
    "empêcher",
    "possible",
    "impossible",
    "pas",
    "plus",
    "jamais",
    "faut",
    "vient",
    "viens",
    "viennent",
    "finir",
    "fini",
    "hâte",
    "temps",
    "façon",
    "moyen",
    "occasion",
    "intention",
    "chance",
    "dit",
    "demande",
    "demandé",
    "promis",
    "content",
    "contente",
];
/// Words before `pour` with which a participle may follow it (`tenu pour avéré`).
const HELD_FOR: &[&str] = &[
    "passe", "passer", "passé", "passée", "passait", "passent", "tenir", "tient", "tenu", "tenue", "tenait", "prendre", "pris", "prise", "laisser",
    "laissé", "laissée", "compter", "compte", "compté", "donner", "donné", "donnée",
];

/// Participles conjugated with `être` that aren't of a regular verb in `-er`.
const BARE_PARTICIPLES: &[&str] =
    &["né", "parti", "sorti", "venu", "devenu", "revenu", "parvenu", "intervenu", "survenu", "mort", "descendu", "reparti", "ressorti"];

/// Determiners that only stand before a singular, whatever comes before them.
const SINGULAR: &[&str] = &["un", "une", "ce", "cette", "mon", "ma", "ton", "ta", "sa", "chaque"];
/// Determiners that only stand before a plural.
const PLURAL: &[&str] = &["des", "ces", "mes", "tes", "ses", "nos", "vos", "leurs", "plusieurs", "quelques"];
/// Numbers before a plural.
const NUMBERS: &[&str] = &[
    "deux",
    "trois",
    "quatre",
    "cinq",
    "six",
    "sept",
    "huit",
    "neuf",
    "dix",
    "onze",
    "douze",
    "treize",
    "quatorze",
    "quinze",
    "seize",
    "vingt",
    "trente",
    "quarante",
    "cinquante",
    "soixante",
    "cent",
];
/// Adjectives that follow `sont` as no noun does.
const ADJECTIVES: &[&str] = &[
    "gentil",
    "sympa",
    "sympathique",
    "content",
    "contente",
    "grand",
    "grande",
    "petit",
    "petite",
    "joli",
    "jolie",
    "belle",
    "beau",
    "bon",
    "bonne",
    "magnifique",
    "superbe",
    "délicieux",
    "facile",
    "difficile",
    "malade",
    "triste",
    "drôle",
    "prêt",
    "prête",
    "important",
    "importante",
    "seul",
    "seule",
    "jeune",
    "vieille",
    "rouge",
    "bleu",
    "bleue",
    "vert",
    "verte",
    "noir",
    "noire",
    "blanc",
    "blanche",
    "rapide",
    "lent",
    "lente",
    "cher",
    "chère",
    "plein",
    "pleine",
    "vide",
    "propre",
    "sale",
    "chaud",
    "chaude",
    "froid",
    "froide",
    "forte",
    "faible",
    "riche",
    "pauvre",
    "différent",
    "différente",
    "nécessaire",
    "possible",
    "impossible",
    "utile",
    "inutile",
    "nombreux",
    "nombreuse",
    "intéressant",
    "intéressante",
    "méchant",
    "méchante",
    "poli",
    "polie",
    "libre",
    "ouvert",
    "ouverte",
    "simple",
    "terrible",
    "horrible",
    "agréable",
    "capable",
    "responsable",
];
/// Prepositions: `le`, `la`, `les` or `leur` after one is an article, never the object of a verb
/// (`dans la rue`), unless an infinitive follows.
const PREPOSITIONS: &[&str] = &["dans", "sur", "sous", "avec", "par", "chez", "contre", "vers", "pendant", "depuis", "selon", "tous", "toutes"];
/// Words the dictionary also has as nouns, which stand uninflected between a plural determiner
/// and its noun, or start another phrase (`les avant-postes`, `des bien nommés`, `les vingt ans`).
const NOT_A_NOUN: &[&str] = &[
    "vingt", "cent", "mille", "tout", "quelque", "environ", "avant", "arrière", "après", "contre", "pour", "bien", "mal", "non", "un", "une",
    "super", "extra", "ultra", "maxi", "mini", "pro", "bio", "standard", "demi", "plein", "haut", "bas", "quasi", "ex", "soi", "entre", "sans",
    "comme", "moi", "toi", "même", "peu", "presque", "encore", "ensemble", "loin", "fait", "tel", "autre", "trop", "très", "jamais", "toujours",
    "souvent", "déjà", "ici", "là", "hier", "demain", "que", "qui", "quoi", "dont", "marron", "orange", "crème", "kaki", "dit", "sept", "huit",
    "neuf", "grâce", "status",
];

/// What the installed dictionary says of a word.
pub(super) struct Lexicon<'a>(pub(super) &'a AffixDict);

impl Lexicon<'_> {
    /// Is `root` the root of a verb in `-er` (`mang`)?
    pub(super) fn verb_root(&self, root: &str) -> bool {
        // `chez` and `fier` are nearly always the preposition and the adjective.
        root.chars().take(2).count() == 2
            && !matches!(root, "ch" | "fi")
            && self.0.is_entry(&format!("{root}er"))
            && self.0.check(&format!("{root}iez"))
    }

    /// The root of `word` when it is a form of a verb in `-er` ending in one of `endings`.
    pub(super) fn root<'w>(&self, word: &'w str, endings: &[&str]) -> Option<&'w str> {
        endings.iter().filter_map(|e| word.strip_suffix(e)).find(|r| self.verb_root(r))
    }

    /// Is `word` a singular noun or adjective: an entry, or the feminine in `-e` of one?
    fn nominal(&self, word: &str) -> bool {
        word.chars().take(3).count() == 3
            && self.0.check(word)
            && (self.0.is_entry(word) || word.strip_suffix('e').is_some_and(|m| self.0.is_entry(m)))
    }

    /// The plural of the singular `word`, when it takes an `-s`.
    fn plural(&self, word: &str) -> Option<String> {
        if word.ends_with(['s', 'x', 'z']) || !self.nominal(word) {
            return None;
        }
        Some(format!("{word}s")).filter(|p| self.0.check(p))
    }

    /// The singular of `word`, when `word` can only be a plural in `-s` (not `cours`, `temps`).
    fn singular<'w>(&self, word: &'w str) -> Option<&'w str> {
        let one = word.strip_suffix('s')?;
        (!self.0.is_entry(word) && !one.ends_with(['s', 'x']) && self.nominal(one)).then_some(one)
    }
}

struct Checker<'a> {
    tokens: Vec<Token<'a>>,
    text: &'a str,
    addresses: Vec<(usize, usize)>,
    found: Vec<Issue>,
}

impl<'a> Checker<'a> {
    fn at(&self, i: usize) -> Option<&Token<'a>> {
        self.tokens.get(i)
    }

    /// The token after `i`, when only spaces come between them.
    fn next(&self, i: usize) -> Option<&Token<'a>> {
        self.at(i + 1).filter(|t| t.follows)
    }

    /// The token before `i`, when only spaces come between them.
    fn before(&self, i: usize) -> Option<&Token<'a>> {
        self.at(i).filter(|t| t.follows)?;
        self.at(i.checked_sub(1)?)
    }

    fn next_is(&self, i: usize, list: &[&str]) -> bool {
        self.next(i).is_some_and(|t| t.is(list))
    }

    fn before_is(&self, i: usize, list: &[&str]) -> bool {
        self.before(i).is_some_and(|t| t.is(list))
    }

    /// Does token `i` start a sentence: the first word, or a capital after `.`, `!` or `?`?
    fn starts_sentence(&self, i: usize) -> bool {
        let Some(t) = self.at(i) else { return false };
        if i == 0 {
            return true;
        }
        t.text.starts_with(char::is_uppercase) && !t.follows
    }

    /// Mark tokens `from..=to` and offer each of `fixes`, with the capital of the text.
    fn mark(&mut self, from: usize, to: usize, message: &str, fixes: &[&str]) {
        let (Some(a), Some(b)) = (self.at(from), self.at(to)) else { return };
        let (start, end) = (a.start, b.end);
        if crate::touches_address(&self.addresses, start, end) {
            return;
        }
        // Inclusive spellings (`les auteur·ice·s`, `des client(e)s`, `un.e élu.e`) and
        // alternatives (`et/ou`) are one word in several pieces.
        let after = self.text.get(end..).unwrap_or("");
        let part = |c: char| matches!(c, '·' | '•' | '(' | '/' | '_');
        if after.starts_with(part)
            || self.text.get(..start).is_some_and(|t| t.ends_with(['·', '•', '/', '_']))
            || after.strip_prefix('.').is_some_and(|r| r.starts_with(char::is_alphanumeric))
        {
            return;
        }
        // One mark a word: the first rule that found it is the surest. The words are read in order,
        // so only the latest marks can overlap this one.
        if self.found.iter().rev().take(4).any(|i| i.start < end && start < i.end) {
            return;
        }
        let capital = a.text.starts_with(char::is_uppercase);
        let fixes: Vec<String> = fixes.iter().map(|f| if capital { capitalize(f) } else { (*f).to_string() }).collect();
        let shown = fixes.iter().map(|f| quoted(f)).collect::<Vec<_>>().join(" ou ");
        self.found.push(issue(start, end, format!("{message}\u{A0}: {shown}"), fixes));
    }

    /// Is token `i` the subject of the verb after it?
    fn subject(&self, i: usize) -> bool {
        let Some(t) = self.at(i).filter(|t| t.is(SUBJECTS)) else { return false };
        // `IL`, `ON`, and a capital inside a sentence, are names.
        if t.text.chars().skip(1).any(char::is_uppercase) || (t.text != t.lower && t.follows && !t.joined) {
            return false;
        }
        match t.lower.as_str() {
            "elle" | "elles" => !t.follows || self.before_is(i, CLAUSE_OPENERS),
            "tu" => !self.before_is(i, BEFORE_PARTICIPLE_TU),
            _ => true,
        }
    }

    /// The verb of the subject at `i`: the token after it and the pronouns between them.
    fn verb_of(&self, i: usize) -> Option<usize> {
        let mut k = i + 1;
        // At most `ne`, two pronouns and `en`.
        while k <= i + 4 && self.at(k).is_some_and(|t| t.follows && t.is(CLITICS)) {
            k += 1;
        }
        self.at(k).filter(|t| t.follows && t.plain()).map(|_| k)
    }

    /// The token after `i` and any adverbs between them (`a déjà mangé`).
    fn past_adverbs(&self, i: usize) -> Option<usize> {
        let mut k = i + 1;
        while k <= i + 3 && self.at(k).is_some_and(|t| t.follows && t.is(ADVERBS)) {
            k += 1;
        }
        self.at(k).filter(|t| t.follows && t.plain()).map(|_| k)
    }

    /// Does a participle conjugated with `être`, or an adjective, follow the auxiliary at `i`
    /// (`je n'est pas allé`)?
    fn arrival(&self, i: usize, lex: &Lexicon) -> bool {
        let Some(k) = self.past_adverbs(i) else { return false };
        self.at(k).is_some_and(|v| {
            v.is(BARE_PARTICIPLES)
                || lex.root(&v.lower, &["é", "ée", "er"]).is_some_and(|r| matches!(r, "all" | "arriv" | "rest" | "tomb" | "rentr" | "entr" | "mont"))
                || (lex.0.is_entry(&v.lower) && lex.root(&v.lower, &["é", "er"]).is_none() && !v.lower.ends_with(['u', 's']))
        })
    }

    /// Is token `i` a verb form, and no noun or adjective: after `ce` it asks for `se`?
    fn reflexive_verb(&self, i: usize, lex: &Lexicon) -> bool {
        self.at(i).filter(|v| v.follows && v.plain()).is_some_and(|v| {
            let w = v.lower.as_str();
            (lex.root(w, &["e", "ent", "er", "ait", "aient", "a"]).is_some() && !lex.0.is_entry(w.strip_suffix("nt").unwrap_or(w)))
                || (w.ends_with("er") && lex.root(w, &["er"]).is_some())
                || matches!(
                    w,
                    "voit"
                        | "voient"
                        | "voir"
                        | "rend"
                        | "rendre"
                        | "met"
                        | "mettre"
                        | "sent"
                        | "sentir"
                        | "dit"
                        | "dire"
                        | "tient"
                        | "tenir"
                        | "perd"
                        | "perdre"
                        | "passe"
                        | "retrouve"
                        | "trouve"
                        | "marie"
                        | "plaint"
                        | "plaindre"
                        | "fait"
                        | "faire"
                        | "taire"
                        | "taisent"
                        | "souvient"
                        | "souvenir"
                )
        })
    }

    /// Words taken for another that sounds alike, told by the forms around them.
    fn sound_alikes(&mut self, i: usize, lex: &Lexicon) {
        let Some(t) = self.at(i) else { return };
        let word = t.lower.clone();
        let subject = i.checked_sub(1).is_some_and(|s| t.follows && self.subject(s));
        match word.as_str() {
            // `nous somme`, `vous ête`.
            "somme" | "sommmes" if self.before_is(i, &["nous"]) => self.mark(i, i, "Verbe « être »", &["sommes"]),
            "ête" if self.before_is(i, &["vous"]) => self.mark(i, i, "Verbe « être »", &["êtes"]),
            // `il on mangé`: `il` and `on` can't both be the subject.
            "on" if self.before_is(i, &["il", "elle"]) && subject => {
                let fix = format!("{}s ont", self.at(i - 1).map_or("", |s| s.lower.as_str()));
                self.mark(i - 1, i, "Sujet pluriel et verbe « avoir »", &[&fix]);
            }
            // `les enfants on faim`, `ses parents son gentils`.
            "on" | "son"
                if self.before(i).is_some_and(|n| lex.singular(&n.lower).is_some())
                    && i >= 2
                    && self.before(i - 1).is_some_and(|d| d.is(PLURAL) || d.lower == "les") =>
            {
                let after = self.next(i).map(|n| n.lower.clone()).unwrap_or_default();
                let adverb = ADVERBS.contains(&after.as_str()) || matches!(after.as_str(), "si" | "assez" | "moins");
                if word == "son"
                    && (adverb
                        || lex.root(&after, &["é", "és", "ée", "ées"]).is_some()
                        || matches!(after.as_str(), "là" | "partis" | "venus" | "arrivés"))
                {
                    self.mark(i, i, "Verbe « être »", &["sont"]);
                } else if word == "on"
                    && (adverb
                        || lex.root(&after, &["é", "er"]).is_some()
                        || matches!(
                            after.as_str(),
                            "faim"
                                | "soif"
                                | "hâte"
                                | "peur"
                                | "froid"
                                | "chaud"
                                | "besoin"
                                | "envie"
                                | "raison"
                                | "tort"
                                | "fait"
                                | "dit"
                                | "pris"
                                | "vu"
                                | "voulu"
                                | "pu"
                                | "dû"
                                | "eu"
                                | "été"
                                | "fini"
                        ))
                {
                    self.mark(i, i, "Verbe « avoir »", &["ont"]);
                }
            }
            // `qu'on ce voit`, `de ce baigner`, `il ce trompe`.
            "ce" if (subject || self.before_is(i, &["on", "ça", "sa", "qui", "de", "pour", "à", "va", "vont", "peut", "doit", "nous", "ils"]))
                && self.reflexive_verb(i + 1, lex)
                && !self.next_is(i, &["baiser", "dîner", "souper", "déjeuner", "goûter", "papier", "métier", "premier", "dernier"])
                // `pour ce faire`, `on utilise pour ce faire`.
                && !(self.before_is(i, &["pour"]) && self.next_is(i, &["faire"]))
                && (!self.before_is(i, &["de", "pour", "à", "va", "vont", "peut", "doit"])
                    || self.next(i).is_some_and(|v| v.lower.ends_with("er") || v.lower.ends_with("re") || v.lower.ends_with("ir"))) =>
            {
                self.mark(i, i, "Homophones « ce » et « se »", &["se"]);
            }
            // `sa ce passe`, `tout sa`, `sa va`.
            "sa" if self.next_is(i, &["ce"]) && self.reflexive_verb(i + 2, lex) => self.mark(i, i, "Homophones « sa » et « ça »", &["ça"]),
            "sa" if self.before_is(i, &["tout"])
                && self.next(i).is_none_or(|n| n.is(&["la", "le", "les", "pour", "et", "mais", "à", "a", "c", "me", "en", "dans", "quand"])) =>
            {
                self.mark(i, i, "Homophones « sa » et « ça »", &["ça"]);
            }
            "sa" if self.next_is(i, &["ma", "ta"])
                && self.next(i + 1).is_some_and(|v| lex.root(&v.lower, &["é", "er"]).is_some() || v.is(&["fait", "plu", "surpris", "pris"])) =>
            {
                self.mark(i, i, "Homophones « sa » et « ça »", &["ça"]);
            }
            // `ma soeur ma dit`, `le garagiste ma expliquer`.
            "ma" | "ta"
                if self.next(i).is_some_and(|v| {
                    v.plain()
                        && (v.is(&[
                            "dit", "fait", "pris", "vu", "plu", "mis", "répondu", "permis", "promis", "appris", "surpris", "écrit", "offert", "rendu",
                        ]) || (lex.root(&v.lower, &["é", "er"]).is_some() && !lex.0.is_entry(&v.lower)
                            || v.lower.ends_with("er") && lex.root(&v.lower, &["er"]).is_some() && gender::of(&v.lower, lex).is_none()))
                }) =>
            {
                self.mark(i, i, "Pronom et verbe « avoir »", &[if word == "ma" { "m’a" } else { "t’a" }]);
                if let Some(root) = self.at(i + 1).and_then(|v| lex.root(&v.lower, &["er"])) {
                    let fix = format!("{root}é");
                    self.mark(i + 1, i + 1, "Participe passé après « avoir »", &[&fix]);
                }
            }
            // `la prochaine foi`, `une foi par an`; `de bonne foi`, `la foi` are right.
            "foi"
                if self.before_is(
                    i,
                    &["prochaine", "dernière", "première", "deuxième", "deux", "trois", "quelques", "plusieurs", "chaque", "autre"],
                ) || (self.before_is(i, &["une"]) && self.next_is(i, &["par", "de", "que", "qu", "encore"])) =>
            {
                self.mark(i, i, "Homophones « foi » et « fois »", &["fois"]);
            }
            // `les gens qui pense`, `un musée qui étais`.
            "qui" => {
                let plural = self.before(i).is_some_and(|n| n.lower == "gens" || (n.plain() && lex.singular(&n.lower).is_some()))
                    && i >= 2
                    && self.before(i - 1).is_some_and(|d| d.is(PLURAL) || d.is(&["les", "de"]))
                    && self.opens_clause(i - 2);
                if plural || (self.before_is(i, &["gens"])) {
                    self.agree_after(i, Person::Plural, lex);
                } else if self.before(i).is_some_and(|n| !n.is(&["moi", "toi", "c"]))
                    && let Some(k) = self.verb_of(i)
                    && let Some(v) = self.at(k)
                    && matches!(v.lower.as_str(), "étais" | "avais" | "faisais" | "allais" | "venais" | "disais" | "voulais" | "pouvais")
                {
                    let fix = v.lower.strip_suffix('s').map(|r| format!("{r}t")).unwrap_or_default();
                    self.mark(k, k, "Accord du verbe avec son sujet", &[&fix]);
                }
            }
            _ => {}
        }
    }

    /// More words taken for another, and a few forms of verbs and numbers.
    fn slips(&mut self, i: usize, lex: &Lexicon) {
        let Some(t) = self.at(i) else { return };
        let word = t.lower.clone();
        let subject = i.checked_sub(1).is_some_and(|s| t.follows && self.subject(s));
        match word.as_str() {
            // `prêt de la gare`; `prêt de 3 000 euros` is a loan.
            "prêt" | "prés"
                if self.next_is(i, &["de", "du", "des"])
                    && (word == "prés"
                        || self
                            .next(i + 1)
                            .is_some_and(|n| n.is(&["la", "chez", "l", "là", "ici", "nous", "vous", "moi", "toi", "lui", "elle", "eux"]))
                        || self.next_is(i, &["des"]))
                    && !self.before_is(i, &["un", "le", "ce", "du", "au", "mon", "son", "les", "des", "nos", "ses", "ton", "de"]) =>
            {
                self.mark(i, i, "Homophones « prêt » et « près »", &["près"]);
            }
            // `il va a la plage`, `je suis a Paris`, `et a bientôt`.
            "a" if !t.joined => {
                // `Google a moins de 2 % du marché`, `la moitié a moins de 20 ans`.
                let holds = self.next_is(i, &["moins"])
                    && self.next_is(i + 1, &["de", "d"])
                    && self.before(i).is_some_and(|b| t.follows && !b.is(&["et", "mais", "ou", "vendu", "vendus", "acheté"]));
                let farewell = !holds
                    && self.next_is(
                        i,
                        &["bientôt", "demain", "dîner", "côté", "peine", "nouveau", "force", "moins", "part", "pied", "droite", "gauche"],
                    )
                    && !self.before(i).is_some_and(|b| b.is(SUBJECTS) || b.is(&["qui", "y", "n", "en", "ça"]));
                let place = self.before_is(
                    i,
                    &[
                        "vais", "vas", "va", "allons", "allez", "vont", "allé", "allée", "allés", "allées", "suis", "sommes", "êtes", "sont",
                        "arrive", "arrivé", "arrivée", "arrivés", "retourne", "habite", "rentre", "reste", "retrouve", "jusque", "face", "quant",
                        "grâce", "pense", "penser", "joue", "jouer", "parle", "parler", "mardi", "lundi", "mercredi", "jeudi", "vendredi", "samedi",
                        "dimanche", "aller", "demain",
                    ],
                );
                // `Lundi a été une mauvaise journée`.
                let verb = self.next(i).is_some_and(|n| {
                    n.is(&["été", "eu", "fait", "lieu", "besoin", "toujours", "déjà", "un", "une", "l", "d"]) || phrases::participle(&n.lower, lex)
                });
                if farewell || (place && !verb) {
                    self.mark(i, i, "Préposition", &["à"]);
                }
            }
            // `si il fait beau`.
            "si" if self.next(i).is_some_and(|n| n.is(&["il", "ils"]) && n.text == n.lower) && !self.before_is(i, &["même-"]) => {
                let fix = format!("s’{}", self.at(i + 1).map_or("", |n| n.lower.as_str()));
                self.mark(i, i + 1, "Élision", &[&fix]);
            }
            // `quelque jours`.
            "quelque"
                if self.next(i).is_some_and(|n| n.plain() && (lex.singular(&n.lower).is_some() || n.is(&["mois", "temps"]) && !n.is(&["temps"]))) =>
            {
                self.mark(i, i, "Accord du déterminant", &["quelques"]);
            }
            // `du premier étages`.
            "premier" | "deuxième" | "troisième" | "dernier" | "première" | "dernière" | "prochain" | "prochaine"
                if self.before_is(i, &["le", "la", "du", "au", "un", "une", "ce", "cette", "mon", "ma", "notre", "votre"]) 
                // `la première et la troisième conditions`.
                && !self.before_is(i - 1, &["et", "ou"]) =>
            {
                if let Some(n) = self.next(i).filter(|n| n.plain())
                    && let Some(one) = lex.singular(&n.lower).map(str::to_string)
                {
                    self.mark(i + 1, i + 1, "Singulier attendu", &[&one]);
                }
            }
            // `j'aurais prit`: the past of `il prit` sounds like the participle.
            "prit" | "mit" | "comprit" | "apprit" | "permit" | "promit" | "surprit" | "conquit" | "finit" | "choisit" | "réussit" | "rendit"
            | "partit" | "sortit" | "sentit" | "dormit" | "put" | "sut" | "voulut" | "reçut" | "vécut"
                if self.behind_auxiliary(i) =>
            {
                let stem = word.strip_suffix('t').unwrap_or(&word);
                let fix = match word.as_str() {
                    "rendit" => "rendu".to_string(),
                    w if w.ends_with("prit") || w.ends_with("mit") || w == "conquit" => format!("{stem}s"),
                    _ => stem.to_string(),
                };
                self.mark(i, i, "Participe passé après « avoir »", &[&fix]);
            }
            // `voulu mangé`.
            // `Voulu épuré et sobre` is about a thing that was wanted so.
            "voulu" | "pu" | "dû" | "su" | "fallu" | "préféré" | "osé" if t.follows && !self.starts_sentence(i) => {
                if let Some(v) = self.next(i).filter(|v| v.plain())
                    && let Some(root) = lex.root(&v.lower, &["é", "ez"])
                {
                    let fix = format!("{root}er");
                    self.mark(i + 1, i + 1, "Infinitif attendu", &[&fix]);
                }
            }
            // `au travaille`.
            "travaille"
                if self.before_is(i, &["au", "du", "le", "un", "mon", "ton", "son", "ce", "de", "notre", "votre"]) && !self.before_is(i, &["je"]) =>
            {
                if !self.before_is(i, &["de", "le", "ce"]) || self.before_is(i, &["de"]) {
                    self.mark(i, i, "Nom attendu", &["travail"]);
                }
            }
            // `qu'ils fallait`, `ils pleut`.
            "fallait" | "faut" | "faudra" | "faudrait" | "pleut" | "pleuvait" | "neige" if self.before_is(i, &["ils"]) => {
                self.mark(i - 1, i - 1, "Sujet impersonnel", &["il"]);
            }
            // `dix heure`, `trois livre`.
            _ if t.is(NUMBERS) && !self.before_is(i, &["tous", "toutes", "un", "le", "chapitre", "numéro", "page", "article"]) => {
                if let Some(n) = self.next(i).filter(|n| {
                    n.plain()
                        && !n.is(NOT_A_NOUN)
                        && !n.is(NUMBERS)
                        && !n.is(&["par", "leur", "derrière", "devant", "sur", "mil"])
                        && !n.lower.ends_with("ième")
                        && !n.lower.ends_with("ant")
                }) && lex.root(&n.lower, &["e"]).is_none()
                    && let Some(many) = lex.plural(&n.lower)
                {
                    self.mark(i + 1, i + 1, "Pluriel attendu", &[&many]);
                }
            }
            // `mais ses faux`.
            "ses" | "ces"
                if self.next_is(
                    i,
                    &[
                        "faux",
                        "vrai",
                        "très",
                        "trop",
                        "facile",
                        "difficile",
                        "possible",
                        "impossible",
                        "pour",
                        "mieux",
                        "nul",
                        "super",
                        "génial",
                        "important",
                        "toi",
                        "eux",
                        "ça",
                        "comme",
                    ],
                ) =>
            {
                self.mark(i, i, "Homophones « ses », « ces » et « c’est »", &["c’est"]);
            }
            // `, peut être une bouteille`.
            "peut" if self.next_is(i, &["être"]) && !t.follows && i > 0 && self.set_apart(i) => self.mark(i, i + 1, "Adverbe", &["peut-être"]),
            // `je pari qu'il vient`.
            _ if self.before_is(i, &["je"])
                && subject
                && t.plain()
                && lex.verb_root(&word)
                && lex.0.is_entry(&word)
                && !word.ends_with(['s', 'x', 'e']) =>
            {
                let fix = format!("{word}e");
                self.mark(i, i, "Accord du verbe avec son sujet", &[&fix]);
            }
            _ => {}
        }
    }

    /// Is token `i` right after a form of `avoir` that has a subject (`j'aurais prit`)?
    fn behind_auxiliary(&self, i: usize) -> bool {
        self.before_is(
            i,
            &[
                "ai", "as", "a", "avons", "avez", "ont", "avais", "avait", "avions", "aviez", "avaient", "aurais", "aurait", "aurions", "auriez",
                "auraient", "aurai", "aura", "auront",
            ],
        )
    }

    /// `ils sont très gentil`: the adjective after `sont` is a plural; after a feminine subject, a
    /// feminine.
    fn adjective_after(&mut self, i: usize, lex: &Lexicon) {
        let Some(t) = self.at(i).filter(|t| t.is(&["sont", "étaient", "seront", "seraient", "sommes"])) else { return };
        let we = t.lower == "sommes";
        if we != self.before_is(i, &["nous"]) {
            return;
        }
        let mut k = i + 1;
        while k <= i + 4
            && self.at(k).is_some_and(|a| {
                a.follows && (a.is(ADVERBS) || a.is(&["si", "assez", "moins", "plutôt", "tellement", "aussi", "surtout", "tous", "toutes"]))
            })
        {
            k += 1;
        }
        let Some(a) = self.at(k).filter(|a| a.follows && a.plain() && !a.is(NOT_A_NOUN)).map(|a| a.lower.clone()) else { return };
        let women = self.before_is(i, &["elles"]);
        // `nous sommes arriver`.
        if let Some(root) = lex.root(&a, &["er"])
            && gender::of(&a, lex).is_none()
        {
            let fix = format!("{root}{}", if women { "ées" } else { "és" });
            self.mark(k, k, "Accord du participe passé", &[&fix]);
            return;
        }
        // Only what the dictionary has as an adjective: it takes a feminine.
        // `bon marché` never changes.
        if a == "bon" && self.next_is(k, &["marché"]) {
            return;
        }
        let adjective = lex.0.is_entry(&a) && ADJECTIVES.contains(&a.as_str()) || lex.root(&a, &["é"]).is_some();
        if adjective && !self.next(k).is_some_and(|n| n.is(&["que", "qu"])) {
            let many = lex.plural(&a).unwrap_or_default();
            if !many.is_empty() {
                let many = if women && !a.ends_with('e') { format!("{a}es") } else { many };
                if lex.0.check(&many) {
                    self.mark(k, k, "Accord de l’adjectif", &[&many]);
                }
            }
        }
    }

    /// Whether `peut être` at `i` may be the adverb: what is before is a whole clause, and what is
    /// after stands alone (`c'était une tasse, peut être un verre`, not `le conte, lui, peut être long`).
    fn set_apart(&self, i: usize) -> bool {
        const AFTER: &[&str] = &[
            "un", "une", "des", "le", "la", "les", "l", "du", "de", "que", "qu", "à", "au", "aux", "je", "j", "tu", "il", "elle", "on", "nous",
            "vous", "ils", "elles", "mon", "ma", "mes", "ton", "ta", "tes", "son", "sa", "ses", "même", "pas", "dans", "pour", "parce", "demain",
            "ce", "c",
        ];
        const VERBS: &[&str] = &[
            "est", "sont", "suis", "es", "a", "ont", "ai", "as", "avons", "avez", "était", "étaient", "avait", "avaient", "sera", "va", "vais",
            "vont", "fait", "faut", "viens", "vient", "peux", "veux", "sais", "vois", "crois", "pense", "prends",
        ];
        let quoted = self.at(i).and_then(|t| self.text.get(..t.start)).is_some_and(|b| b.trim_end().ends_with(['»', '”', '"', ')']));
        !quoted
            && self.next(i + 1).is_none_or(|n| n.is(AFTER))
            && self.near(i).any(|(k, t)| t.is(VERBS) || (t.is(SUBJECTS) && self.subject(k)))
            && !self.near(i).any(|(_, t)| t.is(&["qui", "que", "qu", "dont", "si", "comme"]))
    }

    fn homophones(&mut self, i: usize) {
        let Some(t) = self.at(i) else { return };
        let word = t.lower.clone();
        let sentence = self.starts_sentence(i);
        match word.as_str() {
            "à" if self.before_is(i, &["il", "on"]) && i.checked_sub(1).is_some_and(|s| self.subject(s)) => {
                self.mark(i, i, "Verbe « avoir »", &["a"]);
            }
            "a" if self.before_is(i, &["qu"]) && i >= 2 && self.before_is(i - 1, &["tant"]) => self.mark(i, i, "Préposition", &["à"]),
            "a" => {
                let fixed = self.next(i).is_some_and(|n| match n.lower.as_str() {
                    "partir" | "cause" | "propos" => self.next_is(i + 1, &["de", "du", "des", "d"]),
                    "travers" => true,
                    "condition" => self.next_is(i + 1, &["de", "que", "qu", "d"]),
                    _ => false,
                });
                let phrase = self.before_is(i, &["grâce", "quant", "jusqu"]);
                if (fixed || phrase) && !t.joined || phrase {
                    self.mark(i, i, "Préposition", &["à"]);
                }
            }
            "s" if sentence && t.text == "S" && self.next(i).is_some_and(|n| n.joined && n.lower == "est") => {
                self.mark(i, i + 1, "« C’est » en début de phrase", &["c’est"]);
            }
            "ses" | "ces" if self.next_is(i, &["un", "une", "le", "la", "moi", "lui", "que"]) => {
                self.mark(i, i, "Homophones « ses », « ces » et « c’est »", &["c’est"]);
            }
            "c" if self.next(i).is_some_and(|n| n.joined && n.is(&["est", "était"]))
                && (self.before_is(i, &["il", "on"]) && i.checked_sub(1).is_some_and(|s| self.subject(s))
                    || self.before_is(i, &["qui"])
                        && i >= 2
                        && self.at(i - 1).is_some_and(|q| q.follows)
                        && self.at(i - 2).is_some_and(|c| c.lower == "ce")) =>
            {
                let fix = if self.next_is(i, &["est"]) { "s’est" } else { "s’était" };
                self.mark(i, i + 1, "Verbe pronominal", &[fix]);
            }
            "c" if self.next(i).is_some_and(|n| n.joined && n.lower == "est") && self.before_is(i, &["je"]) => {
                self.mark(i, i + 1, "Verbe « savoir »", &["sais"]);
            }
            "ce" if self.next_is(i, &["sont"]) && self.before_is(i, &["ils"]) => {
                self.mark(i, i, "Verbe pronominal", &["se"]);
            }
            "se" if self.next_is(i, &["qui", "que", "qu", "dont"]) => {
                self.mark(i, i, "Homophones « se » et « ce »", &["ce"]);
            }
            "se" if self.next_is(i, &["matin", "soir", "jour", "moment", "mois", "genre", "document", "problème", "projet"]) => {
                self.mark(i, i, "Homophones « se » et « ce »", &["ce"]);
            }
            "on" | "son" if self.before_is(i, &["ils"]) || (self.before_is(i, &["elles"]) && i.checked_sub(1).is_some_and(|s| self.subject(s))) => {
                let (message, fix) = if word == "on" { ("Verbe « avoir »", "ont") } else { ("Verbe « être »", "sont") };
                self.mark(i, i, message, &[fix]);
            }
            "on" if t.joined && i >= 2 && self.before_is(i, &["n"]) && self.before_is(i - 1, &["ils", "elles"]) => {
                self.mark(i, i, "Verbe « avoir »", &["ont"]);
            }
            "ont" if sentence && self.next_is(i, &["a", "est", "va", "peut", "doit", "ne", "n", "se", "s", "veut", "fait"]) => {
                self.mark(i, i, "Pronom sujet", &["on"]);
            }
            "et" if self.before_is(i, &["il"])
                && self.next(i).is_some_and(|n| !n.is(SUBJECTS) && !n.is(&["nous", "vous", "moi", "lui", "eux"]))
                && i.checked_sub(1).is_some_and(|s| self.subject(s)) =>
            {
                self.mark(i, i, "Verbe « être »", &["est"]);
            }
            "sa" => {
                let verb = self.next_is(
                    i,
                    &[
                        "va", "fait", "sera", "serait", "été", "ne", "n", "m", "me", "se", "s", "veut", "peut", "doit", "dépend", "suffit", "arrive",
                        "existe",
                    ],
                );
                // `comme sa.` ends its phrase, so no noun comes after.
                let ends =
                    self.text.get(t.end..).is_some_and(|r| r.trim_start_matches([' ', '\u{A0}', '\u{202F}']).starts_with(['.', ',', ';', '!', '?']))
                        && self.before_is(i, &["comme", "avec", "pour", "que", "de", "sans", "après", "avant"]);
                if verb || ends {
                    self.mark(i, i, "Homophones « sa » et « ça »", &["ça"]);
                }
            }
            // `y` alone may be a variable (`de y à x`).
            "à" if (self.before_is(i, &["y"]) && i >= 2 && self.before_is(i - 1, &["il", "elle", "on", "n", "qu", "qui"]))
                || (t.joined && self.before_is(i, &["n", "l", "m", "t"])) =>
            {
                self.mark(i, i, "Verbe « avoir »", &["a"]);
            }
            // `il ma dit`, `on la mangé`.
            "ma" | "ta" if self.before_is(i, &["il", "elle", "on"]) && i.checked_sub(1).is_some_and(|s| self.subject(s)) => {
                self.mark(i, i, "Pronom et verbe « avoir »", &[if word == "ma" { "m’a" } else { "t’a" }]);
            }
            "ma" if self.before_is(i, &["tu"]) && i.checked_sub(1).is_some_and(|s| self.subject(s)) => {
                self.mark(i, i, "Pronom et verbe « avoir »", &["m’as"]);
            }
            _ => {}
        }
    }

    /// Set phrases, and the rest of [`Self::homophones`].
    fn locutions(&mut self, i: usize) {
        let Some(t) = self.at(i) else { return };
        let word = t.lower.clone();
        let sentence = self.starts_sentence(i);
        match word.as_str() {
            "sans"
                if self.before_is(i, &["il", "elle", "on"])
                    && self.next_is(i, &["va", "est", "sort", "ira", "allait", "était"])
                    && i.checked_sub(1).is_some_and(|s| self.subject(s)) =>
            {
                self.mark(i, i, "Homophones « sans » et « s’en »", &["s’en"]);
            }
            "ni" if self.before_is(i, &["il", "elle", "on"])
                && self.next_is(i, &["a", "avait", "aura", "est", "va"])
                && i.checked_sub(1).is_some_and(|s| self.subject(s)) =>
            {
                self.mark(i, i, "Homophones « ni » et « n’y »", &["n’y"]);
            }
            "leurs" if self.before_is(i, SUBJECTS) && i.checked_sub(1).is_some_and(|s| self.subject(s)) => {
                self.mark(i, i, "Pronom invariable", &["leur"]);
            }
            "peut-être"
                if self.before_is(i, &["il", "elle", "on", "ça"])
                    && i.checked_sub(1).is_some_and(|s| self.subject(s) || !self.at(s).is_some_and(|t| t.follows)) =>
            {
                self.mark(i, i, "Verbe « pouvoir »", &["peut être"]);
            }
            "peut" if sentence && self.next_is(i, &["être"]) && self.next_is(i + 1, &["que", "qu"]) => {
                self.mark(i, i + 1, "Adverbe", &["peut-être"]);
            }
            "comme" if self.next_is(i, &["même"]) => self.mark(i, i + 1, "Locution", &["quand même"]),
            "en" if self.next_is(i, &["faite", "faites"]) && !self.before_is(i, &["vous", "n"]) && !self.next_is(i + 1, SUBJECTS) && sentence => {
                self.mark(i, i + 1, "Locution", &["en fait"]);
            }
            "près" if self.next_is(i, &["à"]) && self.before_is(i, BEFORE_READY) => self.mark(i, i, "Homophones « près » et « prêt »", &["prêt"]),
            "ai" if t.joined && self.before_is(i, &["n"]) && i >= 2 && self.before_is(i - 1, &["ce"]) => {
                self.mark(i, i, "Verbe « être »", &["est"]);
            }
            "elle" if t.joined && self.before_is(i, &["qu"]) && self.next_is(i, &["heure", "chance", "couleur", "surprise", "horreur"]) => {
                self.mark(i - 1, i, "Homophones « qu’elle » et « quelle »", &["quelle"]);
            }
            "ou" if self.before_is(i, &["d"]) && t.joined => self.mark(i, i, "Lieu ou moment", &["où"]),
            "ou" if self.before_is(i, &["là"])
                && !self.next_is(i, &["là", "ailleurs", "ici", "là-bas", "pas", "non"])
                && self.next(i).is_some_and(|n| n.is(SUBJECTS)) =>
            {
                self.mark(i, i, "Lieu ou moment", &["où"]);
            }
            "tout" if self.next_is(i, &["les"]) && !self.before_is(i, &["le", "du", "au", "un", "avant", "malgré", "après", "surtout", "comme"]) => {
                self.mark(i, i, "Accord", &["tous"])
            }
            "toute" if self.next_is(i, &["les"]) => self.mark(i, i, "Accord", &["toutes"]),
            "tous" if self.next_is(i, &["le"]) && self.next_is(i + 1, &["monde"]) => self.mark(i, i, "Accord", &["tout"]),
            "quelque" if self.next_is(i, &["soit", "soient"]) => {
                let fixes: &[&str] = if self.next_is(i, &["soit"]) { &["quel que", "quelle que"] } else { &["quels que", "quelles que"] };
                self.mark(i, i, "En deux mots devant « être »", fixes);
            }
            // `Si j'aurais su`: the condition takes the imperfect. Inside a sentence `si` may ask a
            // question, which takes the conditional (`je me demande si j'aurais tort`).
            "si" | "s" if sentence && self.next(i).is_some_and(|n| n.is(SUBJECTS) || n.is(&["nous", "vous"])) => {
                let imperfect = |w: &str| {
                    Some(match w {
                        "aurais" => "avais",
                        "aurait" => "avait",
                        "aurions" => "avions",
                        "auriez" => "aviez",
                        "auraient" => "avaient",
                        "serais" => "étais",
                        "serait" => "était",
                        "serions" => "étions",
                        "seriez" => "étiez",
                        "seraient" => "étaient",
                        "pourrais" => "pouvais",
                        "pourrait" => "pouvait",
                        "pourraient" => "pouvaient",
                        "voudrais" => "voulais",
                        "voudrait" => "voulait",
                        "voudraient" => "voulaient",
                        "devrais" => "devais",
                        "devrait" => "devait",
                        "devraient" => "devaient",
                        "saurais" => "savais",
                        "saurait" => "savait",
                        "ferais" => "faisais",
                        "ferait" => "faisait",
                        "irais" => "allais",
                        "irait" => "allait",
                        _ => return None,
                    })
                };
                if let Some(k) = self.verb_of(i + 1)
                    && let Some(fix) = self.at(k).and_then(|v| imperfect(&v.lower))
                {
                    self.mark(k, k, "Pas de conditionnel après « si »", &[fix]);
                }
            }
            _ => {}
        }
    }

    /// The verb after a subject pronoun (`ils mange`, `je finit`, `tu a`).
    fn pronoun_agreement(&mut self, i: usize, lex: Option<&Lexicon>) {
        if !self.subject(i) {
            return;
        }
        let Some(k) = self.verb_of(i) else { return };
        let (Some(s), Some(v)) = (self.at(i), self.at(k)) else { return };
        let verb = v.lower.clone();
        // `ils, entre eux`, sometimes without the comma. `soit` also joins words (`tu soit`).
        if matches!(verb.as_str(), "entre" | "contre") {
            return;
        }
        let person = match s.lower.as_str() {
            "je" | "j" => Person::First,
            "tu" => Person::Second,
            "ils" | "elles" => Person::Plural,
            _ => Person::Third,
        };
        if matches!(s.lower.as_str(), "il" | "elle") && PLURAL_VERBS.contains(&verb.as_str()) {
            let plural = format!("{}s", s.lower);
            self.mark(i, i, "Accord du sujet avec le verbe", &[&plural]);
            return;
        }
        let last = self.before(k).map_or("", |t| t.lower.as_str());
        let fix = match verb.as_str() {
            // `j'est oublié`, `je l'est vu`: the sound is that of `ai`.
            "est" | "es"
                if person == Person::First && (matches!(last, "j" | "l" | "t") || (last == "n" && !lex.is_some_and(|l| self.arrival(k, l)))) =>
            {
                Some("ai".to_string())
            }
            // `je lui est dit`, not `je vous est reconnaissant`.
            "est"
                if person == Person::First
                    && matches!(last, "lui" | "leur" | "les" | "en" | "vous")
                    && self.past_adverbs(k).and_then(|p| self.at(p)).is_some_and(|p| {
                        (p.lower.ends_with('é') || lex.is_some_and(|l| phrases::participle(&p.lower, l)))
                            && !p.is(&["obligé", "dévoué", "destiné", "attaché", "opposé"])
                    }) =>
            {
                Some("ai".to_string())
            }
            // `il a dit qu'il viendrai`: it sounds like `viendrait`, unless the time says otherwise.
            _ if person == Person::Third
                && verb.ends_with("rai")
                && lex.is_some_and(|l| l.0.check(&format!("{verb}t")))
                && !self.near(i).any(|(_, t)| t.is(LATER))
                && !(k + 1..=k + 6).map_while(|n| self.at(n).filter(|t| t.follows)).any(|t| t.is(LATER)) =>
            {
                Some(format!("{verb}t"))
            }
            _ => agree(&verb, person, lex),
        };
        if let Some(fix) = fix {
            self.mark(k, k, "Accord du verbe avec son sujet", &[&fix]);
        }
    }

    /// Does token `i` open a clause: a sentence, or what follows `que`, `si`, `quand`…?
    fn opens_clause(&self, i: usize) -> bool {
        self.starts_sentence(i)
            || self.at(i).is_some_and(|t| !t.follows)
            || self.before_is(i, &["que", "qu", "si", "quand", "lorsque", "lorsqu", "puisque", "puisqu", "car", "mais", "donc"])
    }

    /// The verb and the participle after a noun that opens its clause (`les enfants mange`,
    /// `la porte est fermé`), and after `qui` (`ceux qui mange`).
    fn noun_agreement(&mut self, i: usize, lex: &Lexicon) {
        let Some(t) = self.at(i) else { return };
        if t.lower == "qui" {
            let person = if self.before_is(i, &["ceux", "celles"]) && !self.before_is(i - 1, &["de", "parmi"]) {
                Person::Plural
            } else if self.before_is(i, &["celui", "celle", "ce"]) {
                Person::Third
            } else {
                return;
            };
            self.agree_after(i, person, lex);
            return;
        }
        if !self.opens_clause(i) {
            return;
        }
        // `12 % des inscrits est`, `la « charte » des dessinateurs a`: the subject is before `des`.
        if t.lower == "des"
            && self
                .text
                .get(..t.start)
                .is_some_and(|b| b.trim_end().ends_with(['%', '»', '"', '”', ')']) || b.trim_end().ends_with(|c: char| c.is_ascii_digit()))
        {
            return;
        }
        // `Chaque année sont organisés des concerts`.
        if t.is(&["chaque", "cette", "cet", "ce"])
            && self.next_is(i, &["année", "jour", "mois", "semaine", "été", "hiver", "matin", "soir", "fois", "nuit"])
        {
            return;
        }
        let elided = t.lower == "l";
        let singular = t.is(SINGULAR) || t.is(&["le", "la", "son"]) || elided;
        let plural = t.is(PLURAL) || t.lower == "les";
        let Some(n) = self.next(i).filter(|n| n.plain() && !n.is(COLLECTIVE) && !n.is(NOT_A_NOUN)) else { return };
        let person = if singular && !n.lower.ends_with(['s', 'x', 'z']) && lex.nominal(&n.lower) {
            Person::Third
        } else if plural && (lex.singular(&n.lower).is_some() || n.lower == "gens") {
            Person::Plural
        } else {
            return;
        };
        // The noun first: its determiner may be the mistake (`un maison est fermée`). `mon` and
        // `l'` don't tell the gender (`mon amie est arrivée`).
        let one = lex.singular(&n.lower).unwrap_or(&n.lower);
        let feminine = if t.lower == "un" && one == "somme" {
            // `un somme`, a nap.
            Some(false)
        } else if let Some(g) = gender::of(one, lex) {
            Some(g == Gender::Feminine)
        } else if t.is(&["la", "une", "cette", "ma", "ta", "sa"]) {
            Some(true)
        } else if t.is(&["le", "un", "ce"]) {
            Some(false)
        } else {
            None
        };
        let subject = if self.next_is(i + 1, &["qui"]) { i + 2 } else { i + 1 };
        // `le bien que la liberté peuvent offrir`: after `que` the subject may be further on.
        if person == Person::Plural
            || self.starts_sentence(i)
            || self.next(i + 1).is_some_and(|v| v.is(&["sont", "étaient", "ont"])) && !self.before_is(i, &["que", "qu"])
        {
            self.agree_after(subject, person, lex);
        }
        if subject == i + 1 {
            self.participle_after(subject, person, feminine, lex);
        }
    }

    /// Make the verb after token `i` agree with `person`.
    fn agree_after(&mut self, i: usize, person: Person, lex: &Lexicon) {
        let Some(k) = self.verb_of(i) else { return };
        let Some(v) = self.at(k) else { return };
        let verb = v.lower.clone();
        // An adjective, a participle or another noun may follow the noun (`les pages vide`, `les
        // outils fournis`, `des valeurs positives`).
        let nominal = lex.nominal(&verb) && !SINGULAR_VERBS.contains(&verb.as_str());
        if nominal || matches!(verb.as_str(), "entre" | "contre") || verb.ends_with('s') {
            return;
        }
        if let Some(fix) = agree(&verb, person, Some(lex)) {
            self.mark(k, k, "Accord du verbe avec son sujet", &[&fix]);
        }
    }

    /// Make the participle in `-é` after the noun at `i` and `être` agree with that noun.
    fn participle_after(&mut self, i: usize, person: Person, feminine: Option<bool>, lex: &Lexicon) {
        let many = person == Person::Plural;
        if !self.next(i).is_some_and(|b| BEING.contains(&(b.lower.as_str(), many))) {
            return;
        }
        let Some(k) = self.past_adverbs(i + 1) else { return };
        let Some(v) = self.at(k) else { return };
        let Some(root) = lex.root(&v.lower, &["er", "é", "és", "ée", "ées"]) else { return };
        // `son but est gagner` could be an infinitive: only a verb of movement or state is certain.
        if v.lower.ends_with("er")
            && !many
            && !matches!(root, "tomb" | "arriv" | "rest" | "rentr" | "entr" | "retourn" | "all" | "ferm" | "cass" | "termin")
        {
            return;
        }
        let ending = |feminine: bool| match (feminine, many) {
            (false, false) => "é",
            (true, false) => "ée",
            (false, true) => "és",
            (true, true) => "ées",
        };
        let right: Vec<String> = match feminine {
            Some(f) => vec![format!("{root}{}", ending(f))],
            None => [false, true].map(|f| format!("{root}{}", ending(f))).to_vec(),
        };
        if !right.contains(&v.lower) {
            let fixes: Vec<&str> = right.iter().map(String::as_str).collect();
            self.mark(k, k, "Accord du participe passé", &fixes);
        }
    }

    /// The gender of a determiner before a noun whose gender is known (`un maison`).
    fn gender(&mut self, i: usize, lex: &Lexicon) {
        let Some(t) = self.at(i) else { return };
        if (t.joined && self.before_is(i, &["l", "quelqu"])) || (t.text != t.lower && t.follows) {
            return;
        }
        let Some(n) = self.next(i).filter(|n| n.plain()) else { return };
        // `la numéro 1 mondiale`, `une côté couloir`, `finir par la baiser`, `le porte parole`.
        if (n.lower == "numéro" && self.text.get(n.end..).is_some_and(|r| r.trim_start().starts_with(|c: char| c.is_ascii_digit() || c == 'u')))
            || (n.lower == "côté" && t.is(&["une", "la"]))
            || (n.lower == "baiser" && t.is(&["la"]))
            || (n.lower == "porte" && self.next_is(i + 1, &["parole", "monnaie", "avions", "bonheur"]))
        {
            return;
        }
        // `la cours de l'école`: the noun without `s` is the one that is feminine.
        if n.lower == "cours" && t.is(&["la", "une", "cette", "ma", "ta", "sa"]) {
            if self.before(i).is_none_or(|b| !b.is(SUBJECTS)) {
                self.mark(i + 1, i + 1, "Homophones « cours » et « cour »", &["cour"]);
            }
            return;
        }
        // A word that takes an elision: `mon amie`, `cet homme`.
        let vowel = super::grammar::takes_elision(&n.lower);
        let article = matches!(t.lower.as_str(), "le" | "la");
        // `les client·e·s`, `la chef·fe`: both genders at once.
        if self.text.get(n.end..).is_some_and(|r| r.starts_with(['·', '•', '('])) {
            return;
        }
        // `son habitation`: an `h` word the elision list leaves out may still be mute.
        if t.is(&["mon", "ton", "son", "du", "au"]) && !vowel && n.lower.starts_with('h') {
            return;
        }
        // `faire un somme`, `Ma cas… casquette`.
        if n.lower == "somme" && t.is(&["un"]) || self.text.get(n.end..).is_some_and(|r| r.starts_with(['…', '\u{2011}']) || r.starts_with("...")) {
            return;
        }
        // `il la voyage`: where `la` may be a pronoun, the word after it may be a verb.
        let certain = self.starts_sentence(i) || self.before_is(i, PREPOSITIONS);
        let verb = || lex.root(&n.lower, &["e"]).is_some() || n.lower.ends_with("oir") || n.is(NOUNS_AND_VERBS);
        if article && (vowel || (!certain && verb())) {
            return;
        }
        let Some(noun) = gender::of(&n.lower, lex) else { return };
        let fix = match (t.lower.as_str(), noun) {
            ("un", Gender::Feminine) => "une",
            ("une", Gender::Masculine) => "un",
            ("le", Gender::Feminine) => "la",
            ("la", Gender::Masculine) => "le",
            ("ce" | "cet", Gender::Feminine) => "cette",
            ("cette", Gender::Masculine) if vowel => "cet",
            ("cette", Gender::Masculine) => "ce",
            ("ce", Gender::Masculine) if vowel => "cet",
            ("mon", Gender::Feminine) if !vowel => "ma",
            ("ton", Gender::Feminine) if !vowel => "ta",
            ("son", Gender::Feminine) if !vowel && !self.before_is(i, &["ils", "elles"]) => "sa",
            ("ma", Gender::Masculine) => "mon",
            ("ta", Gender::Masculine) => "ton",
            ("sa", Gender::Masculine) => "son",
            ("du", Gender::Feminine) if !vowel => "de la",
            ("au", Gender::Feminine) if !vowel => "à la",
            _ => return,
        };
        self.mark(i, i, "Genre du nom", &[fix]);
    }

    /// Infinitive or participle: after `avoir` and `être`, a modal verb or a preposition.
    fn infinitive_or_participle(&mut self, i: usize, lex: &Lexicon) {
        let Some(t) = self.at(i) else { return };
        let word = t.lower.clone();
        // `j'ai manger`, `avez-vous manger`.
        let subject = (0..=4).filter_map(|back| i.checked_sub(back + 1)).find(|s| self.subject(*s) && self.verb_of(*s) == Some(i));
        let with_subject = subject.is_some()
            || (word == "avons" && self.before_is(i, &["nous", "n", "l", "y", "les"]))
            || (word == "avez" && self.before_is(i, &["vous", "n", "l", "y", "les"]));
        let inverted =
            matches!(word.as_str(), "ai-je" | "as-tu" | "a-t-il" | "a-t-elle" | "a-t-on" | "avons-nous" | "avez-vous" | "ont-ils" | "ont-elles");
        let have =
            matches!(word.as_str(), "ai" | "as" | "a" | "avons" | "avez" | "ont" | "avais" | "avait" | "avaient" | "aurais" | "aurait" | "auraient");
        if inverted || (have && with_subject) {
            if let Some(k) = self.past_adverbs(i)
                && let Some(root) = self.at(k).and_then(|v| lex.root(&v.lower, &["er"]))
            {
                let fix = format!("{root}é");
                self.mark(k, k, "Participe passé après « avoir »", &[&fix]);
            }
            return;
        }
        // `il commence a manger`, `Paul a manger`.
        if word == "a" && !t.joined && t.follows && !self.before_is(i, &["y", "qui"]) {
            // An unknown word before is another language's (`with a border`).
            if let Some(v) = self.next(i).filter(|v| v.plain())
                && self.before(i).is_some_and(|b| lex.0.check(b.text))
                && let Some(root) = lex.root(&v.lower, &["er"])
            {
                let (participle, infinitive) = (format!("a {root}é"), format!("à {root}er"));
                let fixes = if self.before_is(i, BEFORE_A) || self.before_is(i, ADJECTIVES) {
                    [&*infinitive, &*participle]
                } else {
                    [&*participle, &*infinitive]
                };
                self.mark(i, i + 1, "Participe passé ou infinitif", &fixes);
            }
            return;
        }
        // `il est arriver`, `elle est arrivé`: only straight after a subject pronoun, so neither
        // `partir est mourir` nor `elle s'est lavé les mains`.
        if let Some(s) = i.checked_sub(1).filter(|s| self.subject(*s)).and_then(|s| self.at(s)) {
            let ending = match (s.lower.as_str(), word.as_str()) {
                ("je" | "tu" | "il" | "on", "suis" | "es" | "est" | "était" | "étais" | "sera" | "serait") => Some(""),
                ("elle", "est" | "était" | "sera" | "serait") => Some("e"),
                ("ils", "sont" | "étaient" | "seront" | "seraient") => Some("s"),
                ("elles", "sont" | "étaient" | "seront" | "seraient") => Some("es"),
                _ => None,
            };
            if let Some(ending) = ending {
                if let Some(k) = self.past_adverbs(i)
                    && let Some(v) = self.at(k)
                    // `il est officier`.
                    && !v.is(&["officier", "reporter", "conseiller", "banquier", "pâtissier"])
                {
                    let wrong: &[&str] = if ending.is_empty() { &["er"] } else { &["er", "é"] };
                    if !ending.is_empty() && v.is(BARE_PARTICIPLES) {
                        let fix = format!("{}{ending}", v.lower);
                        self.mark(k, k, "Accord du participe passé", &[&fix]);
                    } else if let Some(root) = lex.root(&v.lower, wrong) {
                        let fix = format!("{root}é{ending}");
                        self.mark(k, k, "Accord du participe passé", &[&fix]);
                    }
                }
                return;
            }
        }
        // `je vais mangé`, `pour mangé`, `avant de mangé`, `prêt à mangé`.
        let wants_infinitive = t.is(MODALS)
            || match word.as_str() {
                "pour" => !self.before_is(i, HELD_FOR),
                "de" => self.before_is(i, BEFORE_DE),
                "à" => self.before_is(i, BEFORE_A),
                _ => false,
            };
        if wants_infinitive {
            let mut k = i + 1;
            while k <= i + 3 && self.at(k).is_some_and(|v| v.follows && v.is(CLITICS)) {
                k += 1;
            }
            let modal = t.is(MODALS);
            if let Some(v) = self.at(k).filter(|v| v.follows && v.plain())
                // `pour blessé léger`, `il veut passé`: the participle is also a noun.
                && (modal || !lex.0.is_entry(&v.lower))
                && let Some(root) = lex.root(&v.lower, &["é", "ez"])
            {
                let fix = format!("{root}er");
                self.mark(k, k, "Infinitif attendu", &[&fix]);
            }
            return;
        }
        // `vous mangé`, `si vous manger`.
        if word == "vous"
            && let Some(v) = self.next(i).filter(|v| v.plain())
        {
            let after_if = self.before_is(i, &["si", "quand"]);
            let wrong: &[&str] = if after_if { &["é", "er"] } else { &["é"] };
            if (after_if || !t.follows)
                && let Some(root) = lex.root(&v.lower, wrong)
            {
                let fix = format!("{root}ez");
                self.mark(i + 1, i + 1, "Accord du verbe avec son sujet", &[&fix]);
            }
        }
    }

    /// The number of the noun or adjective after its determiner.
    fn number(&mut self, i: usize, lex: &Lexicon) {
        let Some(t) = self.at(i) else { return };
        let Some(n) = self.next(i).filter(|n| n.plain() && !n.is(NOT_A_NOUN)) else { return };
        // `les pré‑rendus`: half of a compound; `Les prenant par le bras`: a pronoun.
        if self.text.get(n.end..).is_some_and(|r| r.starts_with('\u{2011}'))
            || (t.is(&["les"]) && n.lower.ends_with("ant") && self.next_is(i + 1, &["par"]))
            // `de les lire`, `ses pieds les lancer`.
            || (t.is(&["les", "la", "le"]) && (n.is(&["lire", "vivre", "suivre", "vendre", "prendre", "mettre", "perdre"]) || lex.root(&n.lower, &["er"]).is_some()))
        {
            return;
        }
        let noun = n.lower.clone();
        // `l'un`, `quelqu'un` are pronouns.
        let pronoun = t.joined && self.before_is(i, &["l", "quelqu"]);
        // `les perdant de vue`, `les appelant`: the pronoun and a present participle.
        let participle = lex.root(&n.lower, &["ant"]).is_some()
            || n.lower.ends_with("çant")
            || n.lower.ends_with("geant")
            || n.is(&[
                "ayant", "étant", "perdant", "prenant", "rendant", "tenant", "voyant", "suivant", "servant", "croyant", "mettant", "faisant",
                "tendant", "battant",
            ]);
        let article = !t.follows && !participle && !n.is(&["lui", "leur", "avoir"])
            || self.before_is(i, PREPOSITIONS)
            || self.before(i).is_some_and(|b| {
                b.is(&["et", "que", "de", "pour", "toutes", "sont"])
                    || lex.root(&b.lower, &["er", "é"]).is_some()
                    || phrases::participle(&b.lower, lex)
            }) && lex.root(&n.lower, &["e"]).is_none()
                && !participle
                && !n.lower.ends_with('r')
                && !n.is(&["lui", "leur", "a", "y", "en"]);
        // `trente et une victimes`.
        let counts = t.is(&["un", "une"])
            && self.before_is(i, &["et"])
            && i >= 2
            && self.before(i - 1).is_some_and(|b| b.is(NUMBERS) || b.is(&["cent", "cents", "mille"]) || b.lower.contains("vingt"));
        // `le langage et le ton employés`.
        if t.lower == "ton" && self.before_is(i, &["le", "un", "ce", "du", "au"]) {
            return;
        }
        let singular = (t.is(SINGULAR) && !pronoun && !counts) || (article && t.is(&["le", "la"]));
        let plural = t.is(PLURAL) || (article && t.is(&["les"]));
        // `son` and `leur` are read apart: `ils son` is a slip, `leur` also a pronoun.
        if singular || (t.lower == "son" && !self.before_is(i, &["ils", "elles"])) {
            if let Some(one) = lex.singular(&noun).filter(|_| noun != "topos") {
                self.mark(i + 1, i + 1, "Singulier attendu", &[one]);
            }
        } else if plural {
            // `les deuxième et troisième lignes`: one of each.
            let one_of_each = noun.ends_with("ième") || matches!(noun.as_str(), "premier" | "première" | "second" | "seconde");
            if one_of_each && (self.next_is(i + 1, &["et", "ou"]) || self.at(i + 2).is_some_and(|t| t.lower.ends_with("ième"))) {
                return;
            }
            if let Some(many) = lex.plural(&noun) {
                self.mark(i + 1, i + 1, "Pluriel attendu", &[&many]);
            }
        } else if t.lower == "leur" && self.before_is(i, PREPOSITIONS) && lex.singular(&noun).is_some() {
            self.mark(i, i, "Accord du déterminant", &["leurs"]);
        }
    }
}

/// The contextual issues of `text`. Without a dictionary (`None`), only the rules on closed lists.
pub(super) fn check(text: &str, dictionary: Option<&AffixDict>) -> Vec<Issue> {
    let mut c = Checker { tokens: tokens(text), text, addresses: crate::addresses(text), found: Vec::new() };
    let lexicon = dictionary.filter(|d| !d.is_empty()).map(Lexicon);
    // Without a dictionary no word is known beyond the closed lists.
    let empty = AffixDict::default();
    let closed = Lexicon(&empty);
    for i in 0..c.tokens.len() {
        c.phrases(i, lexicon.as_ref().unwrap_or(&closed), lexicon.is_some());
        c.homophones(i);
        c.locutions(i);
        c.pronoun_agreement(i, lexicon.as_ref());
        if let Some(lex) = &lexicon {
            c.sound_alikes(i, lex);
            c.slips(i, lex);
            c.infinitive_or_participle(i, lex);
            c.number(i, lex);
            c.adjective_after(i, lex);
            c.gender(i, lex);
            c.noun_agreement(i, lex);
        }
    }
    c.found
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(super) mod tests {
    use super::*;

    /// Verbs in `-er` (`V`), nouns and adjectives with a plural (`S`) or a feminine too (`F`), and
    /// words that only look like them (`danger`, `cours`), written for these tests.
    fn dictionary() -> AffixDict {
        let endings = ["er", "e", "es", "ent", "ez", "iez", "é", "ée", "és", "ées"];
        let mut aff = format!("SET UTF-8\nSFX V Y {}\n", endings.len());
        for e in endings {
            aff.push_str(&format!("SFX V er {e} er\n"));
        }
        aff.push_str("SFX I Y 9\nSFX I r s r\nSFX I r t r\nSFX I r ssent r\nSFX I r ssais r\nSFX I r ssait r\nSFX I r ssaient r\n");
        aff.push_str("SFX I 0 a r\nSFX I 0 as r\nSFX I 0 ai r\nSFX O Y 1\nSFX O 0 ont r\n");
        aff.push_str("SFX D Y 3\nSFX D re 0 re\nSFX D re s re\nSFX D re ent re\n");
        aff.push_str("SFX T Y 3\nSFX T enir iens enir\nSFX T enir ient enir\nSFX T enir iennent enir\n");
        aff.push_str("SFX S Y 1\nSFX S 0 s .\nSFX F Y 3\nSFX F 0 s .\nSFX F 0 e .\nSFX F 0 es .\n");
        let words = [
            "manger/V",
            "arriver/V",
            "porter/V",
            "montrer/V",
            "travailler/V",
            "blesser/V",
            "aimer/V",
            "convier/V",
            "convenir",
            "convient",
            "danger/S",
            "enfant/S",
            "porte/S",
            "montre/S",
            "rue/S",
            "petit/F",
            "blessé/F",
            "cours",
            "fils",
            "fil/S",
            "cour/S",
            "troisième/S",
            "vingt/S",
            "ans",
            "avion/S",
            "commence",
            "finir/IO",
            "attendre/D",
            "fermer/V",
            "problème/S",
            "maison/S",
            "somme/S",
            "terminer/V",
            "homme/S",
            "voiture/S",
            "image/S",
            "amie/S",
            "connaît",
            "connais",
            "vraiment",
            "chef/S",
            "obtenir/T",
            "convenir/T",
            "Paul",
            "il",
            "elle",
            "client/F",
            "viendrai",
            "viendras",
            "viendra",
            "viendront",
            "viendrait",
        ];
        AffixDict::from_hunspell(&aff, &format!("{}\n{}\n", words.len(), words.join("\n")), &[]).unwrap()
    }

    /// The marked words of `text` with their first fix.
    pub(super) fn found(text: &str) -> Vec<(String, String)> {
        let d = dictionary();
        check(text, Some(&d)).into_iter().map(|i| (text[i.start..i.end].to_string(), i.suggestions.first().cloned().unwrap_or_default())).collect()
    }

    pub(super) fn one(text: &str, marked: &str, fix: &str) {
        assert_eq!(found(text), [(marked.to_string(), fix.to_string())], "{text:?}");
    }

    pub(super) fn quiet(texts: &[&str]) {
        for text in texts {
            assert!(found(text).is_empty(), "{text:?} -> {:?}", found(text));
        }
    }

    #[test]
    fn homophones() {
        for (text, marked, fix) in [
            ("Il à faim.", "à", "a"),
            ("Je crois qu’il à faim.", "à", "a"),
            ("On travaille a partir de lundi.", "a", "à"),
            ("S'est une bonne idée.", "S'est", "C’est"),
            ("Ces une belle journée.", "Ces", "C’est"),
            ("Il c'est trompé.", "c'est", "s’est"),
            ("Tout ce qui c'est dit ici.", "c'est", "s’est"),
            ("Je c'est pas.", "c'est", "sais"),
            ("Ils ce sont perdus.", "ce", "se"),
            ("Dis-moi se que tu veux.", "se", "ce"),
            ("Ils on fini.", "on", "ont"),
            ("Ils n'on rien dit.", "on", "ont"),
            ("Ils son grands.", "son", "sont"),
            ("Ont est là.", "Ont", "On"),
            ("Il et tard.", "et", "est"),
            ("Sa va bien.", "Sa", "Ça"),
            ("Fais comme sa.", "sa", "ça"),
            ("Le pays d'ou il vient.", "ou", "où"),
            ("Tout les jours.", "Tout", "Tous"),
            ("Quelque soit le prix.", "Quelque", "Quel que"),
            ("Si j'aurais su.", "aurais", "avais"),
            ("Il y à du monde.", "à", "a"),
            ("Il ma parlé.", "ma", "m’a"),
            ("Il ni a rien.", "ni", "n’y"),
            ("Elle sans va.", "sans", "s’en"),
            ("Je leurs parle.", "leurs", "leur"),
            ("Il peut-être là.", "peut-être", "peut être"),
            ("Peut être que oui.", "Peut être", "Peut-être"),
            ("C'est comme même bien.", "comme même", "quand même"),
            ("Ce n'ai rien.", "ai", "est"),
            ("Je suis près à partir.", "près", "prêt"),
            ("Qu'elle heure est-il ?", "Qu'elle", "Quelle"),
        ] {
            one(text, marked, fix);
        }
        quiet(&[
            "Elle rentre chez elle à midi.",
            "« Viens », dit-il à Paul.",
            "Il et elle sont là.",
            "Elle s'est levée, puis s'est assise.",
            "Ses amis et sa mère, comme sa sœur.",
            "Il est venu, peut-être.",
            "Il est à peu près à midi de là.",
            "Il n'a ni a ni b.",
            "Je ne sais pas qui c'est.",
            "Pour lui c'est clair.",
            "Il se livre et se moque.",
            "Là ou ailleurs, l'un ou l'autre.",
            "Je me demande si j'aurais tort.",
            "Ils ont a priori raison.",
        ]);
    }

    #[test]
    fn verbs_agree_with_their_subject() {
        for (text, marked, fix) in [
            ("Ils mange ici.", "mange", "mangent"),
            ("Je sais qu'ils ne les mange pas.", "mange", "mangent"),
            ("Tu mange ici.", "mange", "manges"),
            ("Il mangent ici.", "mangent", "mange"),
            ("Je peut venir.", "peut", "peux"),
            ("On vas voir.", "vas", "va"),
            ("Tu a raison.", "a", "as"),
            ("J'est faim.", "est", "ai"),
            ("Ils est là.", "est", "sont"),
            ("Il ont faim.", "Il", "Ils"),
            ("Vous mangé trop.", "mangé", "mangez"),
            ("Ils finit.", "finit", "finissent"),
            ("Je finit.", "finit", "finis"),
            ("Ils attend.", "attend", "attendent"),
            ("Il finissais.", "finissais", "finissait"),
            ("Tu finira.", "finira", "finiras"),
            ("Il connais tout.", "connais", "connaît"),
            ("Les enfants mange.", "mange", "mangent"),
            ("Les enfants qui mange.", "mange", "mangent"),
            ("Les enfants est là.", "est", "sont"),
            ("Un enfant mangent ici.", "mangent", "mange"),
            ("Ceux qui mange.", "mange", "mangent"),
        ] {
            one(text, marked, fix);
        }
        quiet(&[
            "Pour elle mangent les enfants.",
            "Il s'est tu a jamais.",
            "Il convient de partir.",
            "Ils, entre eux, montrent tout.",
            "Tu manges, il mange, ils mangent, vous mangez.",
            "Il nous montre la rue.",
            "Je finis, il finit, ils finissent, il finissait.",
            "Le père des enfants mange.",
            "Les enfants finis, les enfants blessés.",
            "La plupart mangent.",
            "Un de ceux qui mange.",
        ]);
    }

    #[test]
    fn infinitive_or_participle() {
        for (text, marked, fix) in [
            ("J'ai manger hier.", "manger", "mangé"),
            ("Il n'a pas encore manger.", "manger", "mangé"),
            ("Avez-vous manger ?", "manger", "mangé"),
            ("Je vais mangé.", "mangé", "manger"),
            ("Vous pouvez mangez.", "mangez", "manger"),
            ("Avant de mangé, viens.", "mangé", "manger"),
            ("Un four pour mangé.", "mangé", "manger"),
            ("Il commence a travailler.", "a travailler", "à travailler"),
            ("Paul a manger.", "a manger", "a mangé"),
            ("Il est arriver.", "arriver", "arrivé"),
            ("Elle est arrivé.", "arrivé", "arrivée"),
            ("Ils sont parti.", "parti", "partis"),
            ("Elles sont déjà arrivé.", "arrivé", "arrivées"),
        ] {
            one(text, marked, fix);
        }
        quiet(&[
            "Elle s'est blessé la main.",
            "Partir est arriver.",
            "Il est arrivé, elle est arrivée.",
            "Les avions porter la voiture.",
            "C'est tenu pour mangé.",
            "Un lit pour blessé.",
            "Il y a danger.",
            "Il va chez Paul.",
        ]);
    }

    #[test]
    fn nouns_agree_with_their_determiner() {
        for (text, marked, fix) in [
            ("Les enfant jouent.", "enfant", "enfants"),
            ("Il voit des porte.", "porte", "portes"),
            ("Un petits chien.", "petits", "petit"),
            ("Dans la rues.", "rues", "rue"),
            ("Avec leur enfants.", "leur", "leurs"),
            ("Il a un maison.", "un", "une"),
            ("La problème est là.", "La", "Le"),
            ("Cette homme.", "Cette", "Cet"),
            ("Il va au maison.", "au", "à la"),
            ("Mon voiture.", "Mon", "Ma"),
            ("La porte est fermé.", "fermé", "fermée"),
            ("Les portes sont fermé.", "fermé", "fermées"),
            ("Un enfant est fermée.", "fermée", "fermé"),
        ] {
            one(text, marked, fix);
        }
        quiet(&[
            "Il les porte et les montre.",
            "Tu le montres.",
            "Mon amie et mon image.",
            "Elle vit son habitation.",
            "La valeur va de y à x.",
            "Sa main, pour la baiser.",
            "Une vraiment petite rue.",
            "Ce qui la fait venir.",
            "La chef·fe, le client·e.",
            "L'un problème, l'autre maison.",
            "Un cours, mon fils.",
            "Les vingt ans.",
            "Les troisième et quatrième rues.",
            "Les client·e·s, des client(e)s, les client.e.s.",
            "Quelques-uns les aiment.",
        ]);
    }

    /// Without a dictionary only the closed lists speak.
    #[test]
    fn no_dictionary() {
        assert_eq!(check("Il à faim.", None).len(), 1);
        assert!(check("Les enfant mange.", Some(&AffixDict::default())).is_empty());
        for (text, fix) in [
            ("Peut tu venir ?", "Peux-tu"),
            ("Il faut que je fais attention.", "fasse"),
            ("Je sais pas.", "Je ne"),
            ("Est ce que tu viens ?", "Est-ce"),
            ("Il a dit quand à moi, je pars.", "quant à"),
            ("Une montre don il parle.", "dont"),
            ("Il viendra le plutôt possible.", "plus tôt"),
            ("Merci pour tous.", "tout"),
            ("Il a beaucoup de cadeau.", "cadeaux"),
        ] {
            let fixes: Vec<_> = check(text, None).into_iter().flat_map(|i| i.suggestions).collect();
            assert_eq!(fixes, [fix], "{text:?}");
        }
        // Told by a dictionary only.
        assert!(check("Porte moi ça. Les enfants, nous serons là. Il a une voiture et un nouveau appareil.", None).is_empty());
    }

    #[test]
    fn an_address_is_not_prose() {
        quiet(&["Voir https://example.com/j'est ici.", "Voir https://example.com/il-à/l'à demain."]);
        one("Voir https://example.com/j'est quand il à faim.", "à", "a");
    }

    /// `un maison` has one mistake: the participle agrees with the noun.
    #[test]
    fn a_participle_follows_the_noun_not_its_wrong_determiner() {
        one("Un maison est fermée.", "Un", "Une");
        one("La problème est fermé.", "La", "Le");
        quiet(&["Un somme est terminé."]);
        let d = dictionary();
        let fixes: Vec<_> = check("Un maison est fermé.", Some(&d)).into_iter().flat_map(|i| i.suggestions).collect();
        assert_eq!(fixes, ["Une", "fermée"]);
    }

    #[test]
    fn suivre_is_not_etre() {
        quiet(&["Tu suis le chemin.", "Je suis le chemin."]);
        one("Tu est là.", "est", "es");
        one("Je vous est reconnaissant.", "est", "suis");
        one("Je vous est obligé.", "est", "suis");
        one("Je leur est déjà parlé.", "est", "ai");
    }

    #[test]
    fn hostile_text_keeps_valid_ranges() {
        let d = dictionary();
        let long = "ils mange les enfant l'l'l'qu'à a manger ".repeat(5_000);
        // One sentence each, with a rule at every clause that looks back in it.
        let unbroken = [
            ("C'est un chat, ", "peut être un chien, "),
            ("Demain, ", "il viendrai, "),
            ("En 1485, ", "prend le titre, "),
            ("Un jour, ", "en plus manger, "),
            ("Hier, ", "ma mère attends, "),
        ]
        .map(|(start, again)| format!("{start}{}", again.repeat(2_000)));
        let short = ["", "'", "l'", "qu'’'", "À", "ils", "il à", "a", "si", "S'", "les\u{301} enfant", "ce\u{200d} sont", "ILS MANGE", "·e l'à·"];
        for text in short.into_iter().chain([long.as_str()]).chain(unbroken.iter().map(String::as_str)) {
            for i in check(text, Some(&d)) {
                assert!(i.start < i.end && text.get(i.start..i.end).is_some(), "{i:?}");
            }
        }
    }
}
