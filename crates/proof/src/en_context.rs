//! English checks that read the words around a word: homophones (`your welcome`, `their is`),
//! `of` for `have`, `then` for `than`, and the verb after a pronoun (`he don't`).
//!
//! Every rule is written for this crate from ordinary school grammar, reads closed word lists and
//! needs no dictionary. A rule stays quiet when the words allow a correct reading.

use crate::affix::capitalize;
use crate::{Issue, IssueKind, ProofLang};

struct Word<'a> {
    start: usize,
    end: usize,
    text: &'a str,
    /// Lower case, with a straight apostrophe.
    lower: String,
    /// Only spaces come between it and the word before.
    follows: bool,
    /// It starts the text, or a mark comes between it and the word before. A tab is neither a
    /// space nor a mark.
    opens: bool,
}

const MODALS: &[&str] = &["could", "should", "would", "might", "must", "couldn't", "shouldn't", "wouldn't", "mightn't", "mustn't"];
const PRONOUNS: &[&str] = &["i", "you", "he", "she", "it", "we", "they"];
/// Words after which a pronoun starts a clause of its own, in the indicative.
const CLAUSE_OPENERS: &[&str] = &["because", "but"];
/// Comparatives that `than` follows.
const COMPARATIVES: &[&str] = &[
    "more", "less", "better", "worse", "rather", "greater", "larger", "smaller", "bigger", "higher", "lower", "faster", "slower", "older", "younger",
    "longer", "shorter", "fewer", "easier", "harder", "stronger", "weaker", "cheaper",
];
/// Words that start the second half of a comparison.
const COMPARED: &[&str] = &[
    "a", "an", "the", "my", "your", "his", "her", "our", "their", "mine", "yours", "ours", "theirs", "me", "him", "us", "them", "this", "that",
    "these", "those", "any", "anything", "anyone", "ever", "expected", "before", "one", "two", "three", "ten", "half", "just", "most", "usual",
];
/// Nouns that belong to someone, which `you're` never stands before. `You're parents now` and
/// `you're friends` say what someone is, so nouns for people aren't here.
const OWNED: &[&str] = &["own", "name", "email", "account", "password", "phone", "house", "job", "opinion", "computer"];
/// Objects that tell `saw` is the past of `see`, not a tool or its verb (`I have saw blades`).
const SEEN: &[&str] = &["him", "me", "you", "us", "anyone", "anybody", "everyone", "everybody"];
/// Verbs after `your going to` and `its going to` that only a future has: `I object to your going
/// to work` and `its going to waste` have a possessive.
const FUTURE: &[&str] = &["be", "have", "need", "want", "like", "love", "hate", "rain", "snow", "win", "lose", "regret", "happen", "take"];
/// Words after which a possessive and its gerund stand (`I object to your not telling me`).
const BEFORE_GERUND: &[&str] =
    &["to", "of", "about", "by", "for", "from", "with", "without", "on", "despite", "mind", "regret", "appreciate", "resent", "prevent"];
/// A past tense and its participle.
const PARTICIPLES: &[(&str, &str)] = &[
    ("went", "gone"),
    ("did", "done"),
    ("ate", "eaten"),
    ("saw", "seen"),
    ("wrote", "written"),
    ("took", "taken"),
    ("gave", "given"),
    ("knew", "known"),
    ("began", "begun"),
    ("chose", "chosen"),
    ("drove", "driven"),
    ("spoke", "spoken"),
    ("drank", "drunk"),
    ("forgot", "forgotten"),
];

/// A base verb that stands straight after `he`, `she` or `it` only when its `-s` is missing. Verbs
/// that are also common nouns or whose past is the same (`put`, `let`) are left out.
const BASE_VERBS: &[&str] = &[
    "want",
    "need",
    "like",
    "love",
    "hate",
    "think",
    "know",
    "say",
    "tell",
    "ask",
    "seem",
    "become",
    "believe",
    "understand",
    "remember",
    "forget",
    "make",
    "take",
    "give",
    "get",
    "come",
    "go",
    "see",
    "look",
    "feel",
    "work",
    "live",
    "speak",
    "talk",
    "write",
    "eat",
    "drink",
    "sleep",
    "run",
    "buy",
    "sell",
    "pay",
    "bring",
    "keep",
    "begin",
    "start",
    "try",
    "use",
    "depend",
    "contain",
    "require",
    "allow",
    "provide",
    "include",
    "appear",
    "happen",
    "mean",
    "belong",
    "exist",
    "consist",
    "arrive",
    "leave",
    "learn",
    "teach",
    "help",
    "play",
    "wear",
    "drive",
    "do",
];
/// Words after `need` the modal (`he need not worry`, `she need only ask`).
const AFTER_MODAL_NEED: &[&str] = &["not", "never", "only", "hardly", "scarcely", "be", "have", "do", "fear"];
/// Words that open a noun: `he need only a pen` lacks the `-s` of the full verb.
const OPENS_NOUN: &[&str] = &["a", "an", "the", "my", "your", "his", "her", "its", "our", "their", "this", "these", "those", "some", "one", "two"];
/// Past tenses and their base form, wrong after `did` or `do` (`didn't went`).
const PASTS: &[(&str, &str)] = &[
    ("went", "go"),
    ("had", "have"),
    ("was", "be"),
    ("were", "be"),
    ("saw", "see"),
    ("knew", "know"),
    ("took", "take"),
    ("gave", "give"),
    ("came", "come"),
    ("made", "make"),
    ("said", "say"),
    ("told", "tell"),
    ("thought", "think"),
    ("got", "get"),
    ("bought", "buy"),
    ("brought", "bring"),
    ("ate", "eat"),
    ("wrote", "write"),
    ("spoke", "speak"),
    ("understood", "understand"),
    ("wanted", "want"),
    ("needed", "need"),
    ("liked", "like"),
    ("worked", "work"),
    ("received", "receive"),
    ("tried", "try"),
];
/// Nouns English doesn't count, written with a plural they don't have.
const UNCOUNTED: &[(&str, &str)] = &[
    ("informations", "information"),
    ("advices", "advice"),
    ("furnitures", "furniture"),
    ("homeworks", "homework"),
    ("luggages", "luggage"),
    ("equipments", "equipment"),
    ("knowledges", "knowledge"),
    ("softwares", "software"),
];

struct Checker<'a> {
    text: &'a str,
    addresses: Vec<(usize, usize)>,
    words: Vec<Word<'a>>,
    found: Vec<Issue>,
}

impl Checker<'_> {
    fn is(&self, i: usize, list: &[&str]) -> bool {
        self.words.get(i).is_some_and(|w| list.contains(&w.lower.as_str()))
    }

    fn next_is(&self, i: usize, list: &[&str]) -> bool {
        self.words.get(i + 1).is_some_and(|w| w.follows) && self.is(i + 1, list)
    }

    fn before_is(&self, i: usize, list: &[&str]) -> bool {
        self.words.get(i).is_some_and(|w| w.follows) && i.checked_sub(1).is_some_and(|b| self.is(b, list))
    }

    /// Does word `i` start a clause: the first word, or one after punctuation?
    fn starts(&self, i: usize) -> bool {
        self.words.get(i).is_some_and(|w| w.opens)
    }

    /// Does `your` or `its` at `i` stand for `you're` or `it's` before `not`? A gerund may follow
    /// (`its not being sold`), and only then a possessive is right.
    fn not_is(&self, i: usize) -> bool {
        self.next_is(i, &["not"])
            && !self.before_is(i, BEFORE_GERUND)
            && !(i + 2..i + 4).any(|k| self.words.get(k).is_some_and(|w| w.follows && w.lower.ends_with("ing")))
    }

    /// Does `your` or `its` at `i` stand for `you're` or `it's` before `going to`?
    fn will(&self, i: usize) -> bool {
        self.next_is(i, &["going"]) && self.next_is(i + 1, &["to"]) && self.next_is(i + 2, FUTURE) && !self.before_is(i, BEFORE_GERUND)
    }

    /// Is word `i` a pronoun that starts its clause (not `the tools I have saw wood`)?
    fn opens_with_pronoun(&self, i: usize) -> bool {
        self.is(i, PRONOUNS) && (self.starts(i) || self.before_is(i, CLAUSE_OPENERS))
    }

    /// Does the clause end after word `i`: the text ends there, or a mark follows?
    fn ends(&self, i: usize) -> bool {
        let rest = self.words.get(i).and_then(|w| self.text.get(w.end..)).unwrap_or("");
        rest.is_empty() || rest.starts_with(['.', ',', ';', '!', '?'])
    }

    fn mark(&mut self, i: usize, fix: &str) {
        let Some(w) = self.words.get(i) else { return };
        if crate::touches_address(&self.addresses, w.start, w.end) {
            return;
        }
        // Capitals throughout (`YOUR WELCOME`) keep no pattern worth guessing.
        let fix = if w.text.starts_with(char::is_uppercase) { capitalize(fix) } else { fix.to_string() };
        let fix = if w.text.contains('’') { fix.replace('\'', "’") } else { fix };
        self.found.push(Issue {
            start: w.start,
            end: w.end,
            kind: IssueKind::Grammar,
            message: format!("Did you mean \"{fix}\"?"),
            suggestions: vec![fix],
            lang: ProofLang::En,
        });
    }

    fn homophones(&mut self, i: usize) {
        let Some(w) = self.words.get(i) else { return };
        let fix = match w.lower.as_str() {
            // `could of course`, `would of necessity`.
            "of" if self.before_is(i, MODALS) && !self.next_is(i, &["course", "necessity", "itself", "themselves"]) && !self.ends(i) => "have",
            "your" if self.next_is(i, &["gonna", "the", "a", "an"]) || self.not_is(i) || self.will(i) => "you're",
            "your" if self.next_is(i, &["welcome"]) && self.starts(i) && self.ends(i + 1) => "you're",
            "you're" if self.next_is(i, OWNED) => "your",
            "its" if self.next_is(i, &["a", "an", "the", "been", "too"]) || self.not_is(i) || self.will(i) => "it's",
            "it's" if self.next_is(i, &["own"]) => "its",
            "their" if self.next_is(i, &["is", "are", "was", "were", "isn't", "aren't", "wasn't", "weren't", "has", "seems"]) => "there",
            "there" | "they're" if self.next_is(i, &["own"]) => "their",
            "then" if self.before_is(i, &["rather"]) && !self.ends(i) => "than",
            "then" if self.before_is(i, COMPARATIVES) && self.next_is(i, COMPARED) => "than",
            "to" if self.before_is(i, &["way", "far"]) && self.next_is(i, &["much", "many", "few", "little", "long", "late", "big", "small"]) => {
                "too"
            }
            "loose"
                if self.before_is(i, &["to", "don't", "will", "can't"]) && self.next_is(i, &["weight", "money", "time", "control", "my", "your"]) =>
            {
                "lose"
            }
            "affect" if self.before_is(i, &["the"]) && self.next_is(i, &["of"]) => "effect",
            "affect" if self.before_is(i, &["an", "no", "any"]) && self.next_is(i, &["on"]) => "effect",
            "advise" if self.before_is(i, &["good", "an", "your", "bad", "of"]) => "advice",
            // `Some advise caution` has a subject and its verb.
            "advise" if self.before_is(i, &["some", "any"]) && !self.starts(i - 1) && self.ends(i) => "advice",
            "passed" if self.before_is(i, &["the"]) && self.ends(i) && i >= 2 && self.is(i - 2, &["in", "from"]) => "past",
            "lets" if self.starts(i) && self.next_is(i, &["go", "see", "say", "talk", "start", "get", "do", "be", "take", "look", "try"]) => "let's",
            // `I am agree`: `agree` is the verb.
            "am" | "are" if self.next_is(i, &["agree"]) && self.before_is(i, PRONOUNS) => {
                let end = self.words.get(i + 1).map_or(0, |w| w.end);
                let marks = self.found.len();
                self.mark(i, if self.before_is(i, &["he", "she", "it"]) { "agrees" } else { "agree" });
                if let Some(issue) = self.found.get_mut(marks) {
                    issue.end = end;
                }
                return;
            }
            "is" if self.starts(i.saturating_sub(1)) && self.before_is(i, &["these", "those"]) => "are",
            "are" if self.starts(i.saturating_sub(1)) && self.before_is(i, &["this"]) => "is",
            "is" if self.starts(i.saturating_sub(1))
                && self.before_is(i, &["there"])
                && self.next_is(i, &["many", "several", "two", "three", "few"]) =>
            {
                "are"
            }
            word => match UNCOUNTED.iter().find(|(many, _)| *many == word) {
                Some((_, one)) => one,
                None => return,
            },
        };
        self.mark(i, fix);
    }

    /// `didn't went`, `does he had`: the base form follows `do`.
    fn after_do(&mut self, i: usize) {
        if !self.is(i, &["didn't", "doesn't", "don't"]) || !self.words.get(i + 1).is_some_and(|w| w.follows) {
            return;
        }
        if self.is(i + 1, &["saw"]) && !self.next_is(i + 1, SEEN) {
            return;
        }
        let Some(fix) = self.words.get(i + 1).and_then(|w| PASTS.iter().find(|(past, _)| *past == w.lower)).map(|(_, base)| *base) else { return };
        self.mark(i + 1, fix);
    }

    /// The verb straight after a pronoun that starts its clause. A question (`does he have`), a
    /// wish (`insist that he have`) and an object (`one of you was`) put a word before it.
    fn agreement(&mut self, i: usize) {
        if !self.opens_with_pronoun(i) || !self.words.get(i + 1).is_some_and(|w| w.follows) {
            return;
        }
        // `I are agree`: the correction of both verbs together is made with the second.
        if self.is(i + 1, &["am", "are"]) && self.next_is(i + 1, &["agree"]) {
            return;
        }
        // `he need not worry`: the modal has no `-s`.
        if self.is(i + 1, &["need"]) && self.next_is(i + 1, AFTER_MODAL_NEED) && !self.next_is(i + 2, OPENS_NOUN) {
            return;
        }
        let Some(verb) = self.words.get(i + 1) else { return };
        let fix = if self.is(i, &["he", "she", "it"]) {
            match verb.lower.as_str() {
                "don't" => "doesn't",
                "have" => "has",
                "haven't" => "hasn't",
                "are" => "is",
                "aren't" => "isn't",
                base if BASE_VERBS.contains(&base) => {
                    let fix = match base.strip_suffix('y') {
                        Some(stem) if base == "try" => format!("{stem}ies"),
                        _ if base.ends_with('o') || base.ends_with("ch") => format!("{base}es"),
                        _ => format!("{base}s"),
                    };
                    self.mark(i + 1, &fix);
                    return;
                }
                _ => return,
            }
        } else {
            let first = self.is(i, &["i"]);
            match verb.lower.as_str() {
                "doesn't" => "don't",
                "has" => "have",
                "hasn't" => "haven't",
                "is" | "are" if first => "am",
                "is" => "are",
                "isn't" if !first => "aren't",
                "was" if !first => "were",
                "wasn't" if !first => "weren't",
                _ => return,
            }
        };
        self.mark(i + 1, fix);
    }

    /// `I have went`, `should have did`.
    fn participle(&mut self, i: usize) {
        let auxiliary = (self.is(i, &["have", "has"]) && (i.checked_sub(1).is_some_and(|p| self.opens_with_pronoun(p)) || self.before_is(i, MODALS)))
            || self.is(i, &["i've", "we've", "they've", "you've"]);
        if !auxiliary || !self.words.get(i + 1).is_some_and(|w| w.follows) {
            return;
        }
        if self.is(i + 1, &["saw"]) && !self.next_is(i + 1, SEEN) {
            return;
        }
        let Some(fix) = self.words.get(i + 1).and_then(|w| PARTICIPLES.iter().find(|(past, _)| *past == w.lower)).map(|(_, p)| *p) else { return };
        self.mark(i + 1, fix);
    }
}

/// The contextual issues of `text`, whose words are at `words`.
pub(crate) fn check(text: &str, words: &[(usize, usize)]) -> Vec<Issue> {
    let mut end = None;
    let words = words
        .iter()
        .filter_map(|&(a, b)| {
            let gap = end.and_then(|e| text.get(e..a));
            end = Some(b);
            let word = text.get(a..b)?;
            let follows = gap.is_some_and(|g| !g.is_empty() && g.chars().all(|c| matches!(c, ' ' | '\u{A0}')));
            let opens = gap.is_none_or(|g| g.is_empty() || g.contains(|c: char| !c.is_whitespace()));
            Some(Word { start: a, end: b, text: word, lower: word.to_lowercase().replace('’', "'"), follows, opens })
        })
        .collect();
    let mut c = Checker { text, addresses: crate::addresses(text), words, found: Vec::new() };
    for i in 0..c.words.len() {
        c.homophones(i);
        c.agreement(i);
        c.participle(i);
        c.after_do(i);
    }
    c.found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<(String, String)> {
        check(text, &crate::words(text))
            .into_iter()
            .map(|i| (text.get(i.start..i.end).unwrap_or("?").to_string(), i.suggestions.first().cloned().unwrap_or_default()))
            .collect()
    }

    #[test]
    fn mistakes_are_marked_with_their_fix() {
        for (text, marked, fix) in [
            ("I could of gone.", "of", "have"),
            ("Your welcome.", "Your", "You're"),
            ("I think your going to win.", "your", "you're"),
            ("Is that you're house?", "you're", "your"),
            ("Its been a while.", "Its", "It's"),
            ("The dog has it's own bed.", "it's", "its"),
            ("The dog has it’s own bed.", "it’s", "its"),
            ("Their is a problem.", "Their", "There"),
            ("They have there own car.", "there", "their"),
            ("This is better then the last one.", "then", "than"),
            ("It is way to much.", "to", "too"),
            ("I want to loose weight.", "loose", "lose"),
            ("He don't know.", "don't", "doesn't"),
            ("We was late.", "was", "were"),
            ("She said no because he have a cold.", "have", "has"),
            ("I have went home.", "went", "gone"),
            ("He want a car.", "want", "wants"),
            ("She try again.", "try", "tries"),
            ("It depend on you.", "depend", "depends"),
            ("He go home.", "go", "goes"),
            ("I didn't went there.", "went", "go"),
            ("I am agree with you.", "am agree", "agree"),
            ("Thanks for the informations.", "informations", "information"),
            ("What is the affect of rain?", "affect", "effect"),
            ("Can you give me some advise?", "advise", "advice"),
            ("Lets go now.", "Lets", "Let's"),
            ("These is mine.", "is", "are"),
            ("There is many ways.", "is", "are"),
            ("You should have did it.", "did", "done"),
            ("I have saw him.", "saw", "seen"),
            ("He am agree with you.", "am agree", "agrees"),
            ("I are agree with you.", "are agree", "agree"),
            ("He need help.", "need", "needs"),
            ("He need only a pen.", "need", "needs"),
            ("I didn't saw you.", "saw", "see"),
            ("Its going to rain.", "Its", "It's"),
            ("Its not fair.", "Its", "It's"),
        ] {
            assert_eq!(found(text), [(marked.to_string(), fix.to_string())], "{text:?}");
        }
    }

    #[test]
    fn correct_text_stays_quiet() {
        for text in [
            "You could of course stay.",
            "Your welcome was warm.",
            "Your going there surprised us.",
            "Its very existence is in doubt.",
            "It got better, then the rain came. It got better then.",
            "Did she go? Let it go. We saw him go.",
            "He lets go of it. We agree. It put us off.",
            "We accept for the moment that it works. I don't advise it.",
            "I didn't, was I wrong?",
            "Does he have time? I insist that he have time.",
            "One of you was late. Neither of they is a phrase.",
            "This led to much debate, known to many people.",
            "He let the dogs loose. Turn to loose sheets.",
            "The tools I have saw wood.",
            "There is their house, and they're home.",
            "If it were so, we were wrong.",
            // `saw` the noun and the verb of a carpenter.
            "I have saw blades in the shed. I didn't saw wood.",
            // A possessive before a gerund.
            "I object to your not telling me. The report led to its not being sold.",
            "They object to its going to waste. Your going to Paris surprised us.",
            "You're parents now. You're friends again.",
            "Please accept for the team. They may accept for the moment.",
            "Some advise caution. He need not worry. She need only ask.",
            // A tab joins words like a space does.
            "I insist that\the have time.",
            "Write to softwares@example.org or read https://example.org/informations today.",
        ] {
            assert!(found(text).is_empty(), "{text:?} -> {:?}", found(text));
        }
    }
}
