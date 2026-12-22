//! Style refinements for Norwegian: English loanwords with an established Norwegian alternative.
//! Optional and off by default ([`crate::check_style_in`]): a style choice, not a mistake, so
//! these are `IssueKind::Style` issues on their own entry point, which [`crate::check_text`] and
//! [`crate::check_text_with`] never call. No wording or examples are taken from any dictionary or
//! proofing tool.

use super::Variety;
use crate::{Issue, IssueKind, ProofLang, words};

/// A message in Bokmål or Nynorsk.
fn say(v: Variety, nb: &str, nn: &str) -> String {
    match v {
        Variety::Bokmal => nb.to_string(),
        Variety::Nynorsk => nn.to_string(),
    }
}

fn issue(start: usize, end: usize, message: String, suggestions: Vec<String>, lang: ProofLang) -> Issue {
    Issue { start, end, kind: IssueKind::Style, message, suggestions, lang }
}

/// `w` with its first letter in upper case.
fn capitalized(w: &str) -> String {
    let mut c = w.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// `fixed` in the case of `original`: all capitals when it is a word of capitals (`DEADLINE`),
/// else its first letter's case.
fn same_case(original: &str, fixed: &str) -> String {
    let mut letters = original.chars().filter(|c| c.is_alphabetic());
    if original.chars().filter(|c| c.is_alphabetic()).count() > 1 && letters.all(char::is_uppercase) {
        fixed.to_uppercase()
    } else if original.chars().next().is_some_and(char::is_uppercase) {
        capitalized(fixed)
    } else {
        fixed.to_string()
    }
}

/// English loanwords with one established Norwegian alternative, compared ignoring case. Only
/// single, invariant words with a clear replacement: one that inflects in use (`laste ned`/
/// `lastet ned` for "download") or that Norwegian has fully adopted as its own, one-word term
/// (`epost`, `jobb`) is left out, since either would cost more false positives than this rule is
/// worth. One table for both varieties: the replacements don't differ.
const ANGLICISMS: &[(&str, &str)] =
    &[("email", "e-post"), ("e-mail", "e-post"), ("deadline", "frist"), ("feedback", "tilbakemelding"), ("password", "passord")];

/// `email` → `e-post`: an English loanword with a Norwegian alternative.
fn anglicisms(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, out: &mut Vec<Issue>) {
    // The enclosing token's range and address classification, shared by every word inside it, so a
    // long address of many matching words is scanned once.
    let mut token = (0, 0, false);
    for (a, b) in ws {
        let Some(w) = text.get(*a..*b) else { continue };
        let lower = w.to_lowercase();
        let Some((_, fixed)) = ANGLICISMS.iter().find(|(wrong, _)| *wrong == lower) else { continue };
        // `email@example.org`: a word inside an address is part of it.
        if *a < token.0 || *a >= token.1 {
            token = crate::enclosing_token(text, *a, *b);
        }
        // `feedback.docx`, `#deadline`, `/home/ola/email/`: part of a file name, hashtag or path.
        if token.2 || super::grammar::in_name(text, *a, *b) {
            continue;
        }
        let fixed = same_case(w, fixed);
        let message = say(v, &format!("Norsk ord i stedet for «{w}»: «{fixed}»"), &format!("Norsk ord i staden for «{w}»: «{fixed}»"));
        out.push(issue(*a, *b, message, vec![fixed], lang));
    }
}

/// Style issues in a paragraph of Norwegian text (`nb` or `nn` locale), in order; none for any
/// other language. Every issue carries `lang`. Off by default: only [`crate::check_style_in`]
/// calls this, never [`super::grammar::check_in`] or [`crate::check_text`].
pub fn check_in(text: &str, lang: ProofLang) -> Vec<Issue> {
    let Some(v) = super::variety(lang) else { return Vec::new() };
    let ws = words(text);
    let mut out = Vec::new();
    anglicisms(text, &ws, v, lang, &mut out);
    out.sort_by_key(|i| (i.start, i.end));
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn nb() -> ProofLang {
        ProofLang::from_tag(Some("nb-NO"))
    }

    fn nn() -> ProofLang {
        ProofLang::from_tag(Some("nn-NO"))
    }

    /// Each issue as the text it covers and its first suggestion.
    fn marks(text: &str, lang: ProofLang) -> Vec<(String, String)> {
        check_in(text, lang)
            .into_iter()
            .map(|i| (text.get(i.start..i.end).unwrap().to_string(), i.suggestions.first().cloned().unwrap_or_default()))
            .collect()
    }

    fn fixes(text: &str, lang: ProofLang, covered: &str, fix: &str) -> bool {
        marks(text, lang).iter().any(|(c, f)| c == covered && f == fix)
    }

    #[test]
    fn an_anglicism_is_offered_its_norwegian_alternative() {
        assert!(fixes("Send meg en email i dag.", nb(), "email", "e-post"));
        assert!(fixes("Fristen er E-Mail i morgen.", nb(), "E-Mail", "E-post"));
        assert!(fixes("Send meg ein deadline i dag.", nn(), "deadline", "frist"));
        for text in ["Send meg en e-post i dag.", "Dette er NASA sitt prosjekt.", "Emily kommer i dag."] {
            assert!(marks(text, nb()).is_empty(), "{text:?}: {:?}", marks(text, nb()));
        }
    }

    #[test]
    fn an_all_capitals_anglicism_gets_an_all_capitals_alternative() {
        assert!(fixes("SEND EMAIL TIL OSS", nb(), "EMAIL", "E-POST"));
        assert!(fixes("DEADLINE er i dag.", nb(), "DEADLINE", "FRIST"));
    }

    #[test]
    fn an_anglicism_in_a_file_name_hashtag_or_path_is_left_alone() {
        for text in ["Les feedback.docx og password.txt.", "Se email_adresse og /home/ola/email/ nå.", "Bruk #deadline som emneknagg."] {
            assert!(marks(text, nb()).is_empty(), "{text:?}: {:?}", marks(text, nb()));
        }
    }

    #[test]
    fn style_issues_are_never_in_the_grammar_or_text_checks() {
        let text = "Send meg en email i dag.";
        assert!(super::super::grammar::check_in(text, nb(), true).iter().all(|i| i.kind != IssueKind::Style));
        assert!(crate::check_text(text, &[(0..text.len(), nb())]).iter().all(|i| i.kind != IssueKind::Style));
        assert!(crate::check_style_in(text, nb()).iter().any(|i| i.kind == IssueKind::Style));
    }
}
