//! Names of documents, pictures and fonts that stand in a text without a path.
//!
//! A quoted name is hidden whole, spaces and all. Elsewhere the last word before the extension is hidden, since nothing tells
//! where a name with spaces starts in a sentence.

// lightcraft: crates/ui-egui/src/bug_report.rs (`hide_photo_names`)

use super::path::closing_quote;
use super::scan::{before, char_at, char_before, folded, next, part, rest, run};
use super::tables::FOLDERS;
use super::{Masks, is_mark};
use crate::text::{Edit, ReportText};

/// Where a name could start while the text is read.
#[derive(Default)]
struct Reader {
    /// After the last space.
    word: usize,
    /// After the quote that is open, and the character that closes it.
    quote: Option<(usize, char)>,
    /// After the last name that was hidden.
    done: usize,
}

impl Reader {
    fn read(&mut self, t: &str, at: usize, c: char) {
        let after = next(t, at);
        if c == '\n' {
            *self = Reader { word: after, quote: None, done: after };
        } else if c.is_whitespace() {
            self.word = after;
        } else if let Some((_, close)) = self.quote {
            // The apostrophe in `O'Brien` closes nothing.
            if c == close && !(c == '\'' && char_at(t, after).is_some_and(char::is_alphanumeric)) {
                self.quote = None;
                self.word = after;
            }
        } else if let Some(close) = closing_quote(c)
            && !(c == '\'' && char_before(t, at).is_some_and(char::is_alphanumeric))
        {
            self.quote = Some((after, close));
        }
    }

    fn name_start(&self, t: &str, dot: usize) -> usize {
        match self.quote {
            Some((open, _)) if open >= self.done => open,
            _ => word_start(t, self.word.max(self.done), dot),
        }
    }
}

/// Leaves out what stands before a name in a word: `(a.ai`, `file=a.ai`, `label:a.ai`, and the comma after a hidden name.
fn word_start(t: &str, start: usize, dot: usize) -> usize {
    let word = part(t, start, dot);
    let sign = word.rfind(['=', ':', '"', '`']).map_or(0, |i| i + 1);
    let name = rest(word, sign).trim_start_matches([',', ';', '|', '>', ')', ']', '}', '\'']);
    let tail = name.trim_start_matches(['(', '[', '{', '<']);
    let opens = name.len() - tail.len();
    let open = if opens == 0 {
        0
    } else {
        let closes = [('(', ')'), ('[', ']'), ('{', '}'), ('<', '>')].map(|(open, close)| (open, tail.contains(close)));
        before(name, opens).char_indices().find(|&(_, c)| closes.contains(&(c, true))).map_or(opens, |(i, _)| i)
    };
    dot - (name.len() - open)
}

/// Hides each name with the extension of a document, and the folders before it in a relative path.
pub(super) fn file_names(masks: &Masks, text: &ReportText) -> Vec<Edit> {
    let t = text.as_str();
    let mut edits = Vec::new();
    let mut reader = Reader::default();
    let mut at = 0;
    while let Some(c) = char_at(t, at) {
        let after = next(t, at);
        if c == '.' {
            let end = run(t, after, |c| c.is_ascii_alphanumeric());
            let ends = !char_at(t, end).is_some_and(char::is_alphanumeric);
            if end > after && ends && masks.is_document(part(t, after, end)) {
                let start = reader.name_start(t, at);
                // `https://example.ai` is a website that stays.
                let website = part(t, start, at).starts_with("//");
                if start < at && !website && !hidden_before(t, start, at) && !masks.is_own(&folded(part(t, start, end))) {
                    hide_names(masks, t, start, at, &mut edits);
                }
                reader.done = end;
            }
        }
        reader.read(t, at, c);
        at = after;
    }
    edits
}

/// Whether the name that ends at `dot` is a mark already, alone or as the last one of a path.
fn hidden_before(t: &str, start: usize, dot: usize) -> bool {
    let stem = part(t, start, dot);
    let mark = stem.rfind('<').unwrap_or(stem.len());
    is_mark(rest(stem, mark)) && (mark == 0 || before(stem, mark).ends_with(['/', '\\']))
}

fn hide_names(masks: &Masks, t: &str, start: usize, dot: usize, edits: &mut Vec<Edit>) {
    let mut at = start;
    for name in part(t, start, dot).split(['/', '\\']) {
        let end = at + name.len();
        let plain = folded(name);
        if end == dot {
            edits.push(Edit::new(at..end, "<file>"));
        } else if !name.is_empty()
            && !is_mark(name)
            && !matches!(name, "~" | "." | "..")
            && !FOLDERS.contains(&plain.as_str())
            && !masks.is_own(&plain)
        {
            edits.push(Edit::new(at..end, "<folder>"));
        }
        at = end + 1;
    }
}
