//! Spelling against a Hunspell dictionary and the generic checks (repeated words, spacing) for a
//! language written in one script, with that language's messages. A language gives its
//! [`Script`] (which characters are its letters and digits) and its [`Rules`]; Gujarati and Hindi
//! share this one copy.

use crate::affix::AffixDict;
use crate::{Issue, IssueKind, ProofLang, words};

/// What the checks need to know about a script.
pub(crate) struct Script {
    /// Is `c` of the script, as far as a word goes: kept when a word is trimmed, and a word with
    /// none is in another script (and never marked).
    pub(crate) in_words: fn(char) -> bool,
    /// Is `c` one of the script's letters or marks (its digits and punctuation are not)? Words
    /// of one letter are accepted, and only words of letters are repeated words.
    pub(crate) is_letter: fn(char) -> bool,
    /// Is `c` one of the script's digits? (ASCII digits always are digits.)
    pub(crate) is_digit: fn(char) -> bool,
    /// Another spelling of a word the dictionary may list instead (Devanagari's nukta letters,
    /// [`crate::devanagari::nukta_variant`]).
    pub(crate) variant: Option<fn(&str) -> Option<String>>,
}

/// Is `word` spelled correctly against `d`, the dictionary of a language written in `script`?
/// Numbers, single letters, words with digits (when `opts` ignores them) and words in other
/// scripts are accepted, and so is every word when `d` is empty.
pub(crate) fn is_correct(script: &Script, d: &AffixDict, word: &str, opts: &crate::Options) -> bool {
    if d.is_empty() {
        return true;
    }
    let w = trimmed(script, word);
    let letter_count = w.chars().filter(|&c| (script.is_letter)(c) || c.is_alphabetic()).count();
    if letter_count <= 1 || (opts.ignore_numbers && w.chars().any(char::is_numeric)) {
        return true;
    }
    // A word in another script (or with no character of this one) is not marked by this dictionary.
    if !w.chars().any(script.in_words) {
        return true;
    }
    if w.contains('-') {
        // The whole word first, as Hunspell does: a hyphenated entry or user word. Its parts may
        // be spelled as the script's variant only when the dictionary does not forbid the whole.
        let variants = !forbidden(d, w);
        return known(script, d, w, true)
            || w.split('-').all(|p| p.chars().count() <= 1 || !p.chars().any(script.in_words) || known(script, d, p, variants));
    }
    known(script, d, w, true)
}

/// [`is_correct`] for a language whose text may have a vowel letter typed in parts (`अ` + `ा` for
/// `आ`, [`crate::vowel_letters`]): such a word is also looked up as it should be typed, since the
/// grammar check reports the parts ([`Rules::in_parts`]) and the word should not be marked twice.
/// It is tried as typed first, so a word added to the user dictionary (or ignored) typed in parts
/// still matches. When composing changed the word, each part of a hyphenated word may match
/// either way on its own, unless the dictionary forbids the whole word, as typed or fixed; a part
/// with punctuation trimming would remove (`घर-'शहर`) is looked up untrimmed, as [`is_correct`]
/// looks up the parts, as typed or fixed. A word composing leaves as it is gets [`is_correct`]'s
/// answer.
pub(crate) fn is_correct_in_parts(
    script: &Script,
    sequences: crate::vowel_letters::Sequences,
    d: &AffixDict,
    word: &str,
    opts: &crate::Options,
) -> bool {
    let correct = |w: &str| is_correct(script, d, w, opts);
    let fixed = crate::vowel_letters::compose(word, sequences);
    if correct(word) || fixed.as_deref().is_some_and(correct) {
        return true;
    }
    let w = trimmed(script, word);
    let whole_forbidden = forbidden(d, w) || fixed.as_deref().is_some_and(|f| forbidden(d, trimmed(script, f)));
    fixed.is_some()
        && w.contains('-')
        && !whole_forbidden
        && w.split('-').all(|part| {
            if trimmed(script, part) == part {
                is_correct_in_parts(script, sequences, d, part, opts)
            } else {
                part.chars().count() <= 1
                    || !part.chars().any(script.in_words)
                    || known(script, d, part, true)
                    || crate::vowel_letters::compose(part, sequences).is_some_and(|f| known(script, d, &f, true))
            }
        })
}

/// `word` without the punctuation around it that [`is_correct`] does not spell (quotes, and
/// apostrophes and hyphens at its ends).
pub(crate) fn trimmed<'a>(script: &Script, word: &'a str) -> &'a str {
    let w = word.trim_matches(|c: char| !c.is_alphanumeric() && !(script.in_words)(c) && !matches!(c, '\'' | '’' | '-'));
    w.trim_matches(['\'', '’', '-'])
}

/// Does the dictionary forbid `w`, as typed or without its joiners?
pub(crate) fn forbidden(d: &AffixDict, w: &str) -> bool {
    d.forbids(w) || (w.contains(crate::indic::is_joiner) && d.forbids(&w.replace(crate::indic::is_joiner, "")))
}

/// Is one word (no hyphens) in the dictionary or the user dictionary, spelled as it is or, when
/// `variants` allows and the dictionary forbids neither spelling of the word ([`forbidden`]), as
/// the script's [`Script::variant`]? A word with a zero-width joiner or non-joiner (`પુસ્` U+200D
/// `તક`) is tried as typed, then without its joiners, as a dictionary that ignores them
/// (Hunspell's `IGNORE`) would: they choose how a conjunct is drawn, not how the word is spelled.
fn known(script: &Script, d: &AffixDict, w: &str, variants: bool) -> bool {
    let listed = |w: &str| d.check(w) || crate::in_user_dictionary(&w.to_lowercase());
    let variants = variants && !forbidden(d, w);
    let spelled = |x: &str| listed(x) || (variants && script.variant.and_then(|v| v(x)).is_some_and(|v| listed(&v)));
    spelled(w) || (w.contains(crate::indic::is_joiner) && spelled(&w.replace(crate::indic::is_joiner, "")))
}

/// A language's script, messages and choices for [`check`].
pub(crate) struct Rules {
    /// The language the issues are in.
    pub(crate) lang: ProofLang,
    /// Its script.
    pub(crate) script: &'static Script,
    /// The vowel letters its script should not see typed in parts, and the message of a word
    /// that has one ([`crate::vowel_letters`]).
    pub(crate) in_parts: Option<&'static crate::vowel_letters::InParts>,
    /// A repeated word's message, before `: “word”`.
    pub(crate) repeated_word: &'static str,
    /// A space before punctuation.
    pub(crate) space_before_punctuation: &'static str,
    /// Two or more spaces.
    pub(crate) double_space: &'static str,
    /// Is a word written twice in a row a likely mistake? A language that doubles words on
    /// purpose answers no for those words.
    pub(crate) flag_repeat: fn(&str) -> bool,
}

/// Repeated words and spacing problems in `text`, with `rules`' messages. A space before `,`,
/// `;`, `:`, `!`, `?` or `.` is flagged, except in a ratio or score (`3 : 1`, in ASCII or the
/// script's digits) and before a decimal point; a space before any other mark (the danda `।`
/// among them) is not. A word with a vowel letter typed in parts ([`Rules::in_parts`]) is
/// reported with the word as it should be typed.
pub(crate) fn check(text: &str, rules: &Rules) -> Vec<Issue> {
    let mut issues = Vec::new();
    let ws = words(text);
    repeated_words(text, &ws, rules, &mut issues);
    spaces(text, rules, &mut issues);
    if let Some(in_parts) = rules.in_parts {
        letters_in_parts(text, &ws, in_parts, rules, &mut issues);
    }
    issues.sort_by_key(|i| (i.start, i.end));
    issues
}

fn issue(rules: &Rules, start: usize, end: usize, message: String, suggestions: Vec<String>) -> Issue {
    Issue { start, end, kind: IssueKind::Grammar, message, suggestions, lang: rules.lang }
}

fn repeated_words(text: &str, ws: &[(usize, usize)], rules: &Rules, v: &mut Vec<Issue>) {
    for pair in ws.windows(2) {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(w0), Some(w1), Some(gap)) = (text.get(*a0..*b0), text.get(*a1..*b1), text.get(*b0..*a1)) else { continue };
        if !gap.is_empty()
            && gap.chars().all(char::is_whitespace)
            && w0.chars().all(|c| c.is_alphabetic() || (rules.script.is_letter)(c) || crate::indic::is_joiner(c))
            && w0 == w1
            // The words a language repeats on purpose are listed without joiners (`જલ્દી`), so
            // `જલ્` U+200D `દી` twice is the same intentional repeat.
            && (rules.flag_repeat)(&w0.replace(crate::indic::is_joiner, ""))
        {
            v.push(issue(rules, *a0, *b1, format!("{}: “{w1}”", rules.repeated_word), vec![w0.to_string()]));
        }
    }
}

fn letters_in_parts(text: &str, ws: &[(usize, usize)], in_parts: &crate::vowel_letters::InParts, rules: &Rules, v: &mut Vec<Issue>) {
    for &(a, b) in ws {
        if let Some(fixed) = text.get(a..b).and_then(|w| crate::vowel_letters::compose(w, in_parts.sequences)) {
            v.push(issue(rules, a, b, in_parts.message.into(), vec![fixed]));
        }
    }
}

fn spaces(text: &str, rules: &Rules, v: &mut Vec<Issue>) {
    let is_digit = |c: char| c.is_ascii_digit() || (rules.script.is_digit)(c);
    for (i, c) in text.char_indices() {
        if c != ' ' {
            continue;
        }
        let rest = text.get(i + 1..).unwrap_or("");
        let mut it = rest.chars();
        let Some(p) = it.next() else { continue };
        let after = it.next();
        // A ratio/score keeps the spaces in digit-space-colon-space-digit (ASCII or the script's digits).
        let ratio = p == ':'
            && text.get(..i).and_then(|before| before.chars().next_back()).is_some_and(is_digit)
            && after == Some(' ')
            && it.next().is_some_and(is_digit);
        let flag = !ratio
            && match p {
                ',' => true,
                ';' => !matches!(after, Some(')' | '(' | '-' | 'P' | 'D')),
                '.' => !matches!(after, Some('.')) && !after.is_some_and(|a| a.is_ascii_digit()),
                ':' | '!' | '?' => after.is_none_or(|a| a.is_whitespace() || matches!(a, '"' | '”' | '’' | '!' | '?')),
                _ => false,
            };
        if flag {
            v.push(issue(rules, i, i + 1 + p.len_utf8(), rules.space_before_punctuation.into(), vec![p.to_string()]));
        }
    }
    for run in crate::space_runs(text) {
        v.push(issue(rules, run.start, run.end, rules.double_space.into(), vec![" ".into()]));
    }
}
