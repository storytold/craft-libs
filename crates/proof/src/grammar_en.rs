//! The English grammar rules.

use super::{Issue, IssueKind, ProofLang, space_runs, words};

/// Grammar issues in a paragraph of English text.
pub fn check_grammar(text: &str) -> Vec<Issue> {
    grammar_en(text, true)
}

/// The English rules; `capital_first` is whether the text's first word must start a sentence
/// with a capital (false for a list item, which may be a fragment).
pub(super) fn grammar_en(text: &str, capital_first: bool) -> Vec<Issue> {
    let mut v = Vec::new();
    let ws = words(text);
    for pair in ws.windows(2) {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(w0), Some(w1), Some(gap)) = (text.get(*a0..*b0), text.get(*a1..*b1), text.get(*b0..*a1)) else { continue };
        if gap.trim().is_empty()
            && w0.eq_ignore_ascii_case(w1)
            && w0.chars().all(char::is_alphabetic)
            && !matches!(w0.to_lowercase().as_str(), "had" | "that" | "bye" | "so")
        {
            v.push(Issue {
                start: *a0,
                end: *b1,
                kind: IssueKind::Grammar,
                message: format!("Repeated word: \"{w1}\""),
                suggestions: vec![w0.to_string()],
                lang: ProofLang::En,
            });
        }
        if gap == " " && (w0 == "a" || w0 == "A") && w1.chars().next().is_some_and(|c| "aeiouAEIOU".contains(c)) && !starts_consonant_sound(w1) {
            v.push(Issue {
                start: *a0,
                end: *b0,
                kind: IssueKind::Grammar,
                message: "Use \"an\" before a vowel sound".into(),
                suggestions: vec![if w0 == "A" { "An" } else { "an" }.into()],
                lang: ProofLang::En,
            });
        }
        if gap == " "
            && (w0 == "an" || w0 == "An")
            && w1.chars().next().is_some_and(|c| c.is_alphabetic() && !"aeiouAEIOUhH".contains(c))
            && !w1.chars().all(char::is_uppercase)
        {
            v.push(Issue {
                start: *a0,
                end: *b0,
                kind: IssueKind::Grammar,
                message: "Use \"a\" before a consonant sound".into(),
                suggestions: vec![if w0 == "An" { "A" } else { "a" }.into()],
                lang: ProofLang::En,
            });
        }
    }
    v.extend(crate::en_context::check(text, &ws));
    // Space before punctuation; doubled spaces.
    for (i, _) in text.match_indices(" ,").chain(text.match_indices(" .")).chain(text.match_indices(" ;")) {
        if text.get(i + 2..).is_some_and(|r| r.starts_with('.') || r.starts_with(',')) {
            continue; // "..." or numbers like " .5"
        }
        v.push(Issue {
            start: i,
            end: i + 2,
            kind: IssueKind::Grammar,
            message: "Remove the space before the punctuation".into(),
            suggestions: vec![text.get(i + 1..i + 2).unwrap_or("").to_string()],
            lang: ProofLang::En,
        });
    }
    for run in space_runs(text) {
        v.push(Issue {
            start: run.start,
            end: run.end,
            kind: IssueKind::Grammar,
            message: "Extra space".into(),
            suggestions: vec![" ".into()],
            lang: ProofLang::En,
        });
    }
    // Sentence start capital.
    let mut after_end = capital_first;
    for (a, b) in &ws {
        let Some(w) = text.get(*a..*b) else { continue };
        if after_end && w.chars().next().is_some_and(char::is_lowercase) && w.chars().all(char::is_alphabetic) && !crate::in_address(text, *a, *b) {
            let fixed: String = w.chars().next().map(|f| f.to_uppercase().chain(w.chars().skip(1)).collect()).unwrap_or_default();
            v.push(Issue {
                start: *a,
                end: *b,
                kind: IssueKind::Grammar,
                message: "Capitalize the first word of a sentence".into(),
                suggestions: vec![fixed],
                lang: ProofLang::En,
            });
        }
        let tail = text.get(*b..).unwrap_or("");
        // The full stop right after "e.g." or "i.e." ends no sentence, but a question mark after it
        // still ends one, and a full stop after a closing quote isn't the abbreviation's own.
        after_end = ends_sentence(tail) && !tail.strip_prefix('.').is_some_and(|rest| !ends_sentence(rest) && ends_e_g_or_i_e(text, *a, *b));
    }
    v.sort_by_key(|i| i.start);
    v
}

/// Does `tail`, the text after a word, end a sentence: a full stop, `!` or `?` after any closing
/// quotes or brackets, then a space after any further marks? Two or more dots are an ellipsis, not
/// a full stop ending a sentence. A Unicode ellipsis (U+2026) does not match sentence-ending
/// punctuation either.
fn ends_sentence(tail: &str) -> bool {
    let punctuation = tail.trim_start_matches(['"', '”', ')', '\'']);
    matches!(punctuation.chars().next(), Some('.' | '!' | '?'))
        && !punctuation.starts_with("..")
        && punctuation.trim_start_matches(['.', '!', '?', '"', '”', ')']).starts_with(' ')
}

/// Is the word at `a..b` of `text` the end of "e.g." or "i.e." without its last full stop, in any
/// case, or "eg" or "ie" in lower case or with a capital first letter? That full stop ends no
/// sentence: `(e.g. answers)`. "IE." (the browser) and "EG." in capitals still end one.
fn ends_e_g_or_i_e(text: &str, a: usize, b: usize) -> bool {
    // From the start of the word's whitespace-delimited token, past opening brackets and quotes.
    let start = text.get(..a).and_then(|t| t.char_indices().rev().find(|(_, c)| c.is_whitespace())).map_or(0, |(i, c)| i + c.len_utf8());
    let lead = text.get(start..b).unwrap_or("").trim_start_matches(['(', '[', '"', '“', '‘', '\'']);
    ["e.g", "i.e"].iter().any(|abbreviation| lead.eq_ignore_ascii_case(abbreviation)) || matches!(lead, "eg" | "ie" | "Eg" | "Ie")
}

fn starts_consonant_sound(w: &str) -> bool {
    let l = w.to_lowercase();
    ["uni", "use", "usu", "eu", "one", "once", "ubiq", "uti", "ure", "uro"].iter().any(|p| l.starts_with(p))
}
