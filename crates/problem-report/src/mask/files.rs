//! Names of documents, pictures and fonts that stand in a text without a path.
//!
//! A quoted name is hidden whole, spaces and all. Elsewhere the last word before the extension is hidden, since nothing tells
//! where a name with spaces starts in a sentence.

// lightcraft: crates/ui-egui/src/bug_report.rs (`hide_photo_names`)

use super::path::closing_quote;
use super::quotes::closes;
use super::scan::{before, char_at, char_before, escape_level, folded, next, part, rest, run};
use super::tables::FOLDERS;
use super::{Masks, is_mark};
use crate::text::{Edit, ReportText};

/// A quote that is open.
struct Quote {
    /// After the opening quote.
    start: usize,
    /// The closing quote, when it is on the same line.
    end: Option<usize>,
}

/// Where a name could start while the text is read.
#[derive(Default)]
struct Reader {
    /// After the last space.
    word: usize,
    quote: Option<Quote>,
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
        } else if let Some(quote) = &self.quote {
            if quote.end == Some(at) {
                self.quote = None;
                self.word = after;
            }
        } else if let Some(close) = closing_quote(c)
            && !(c == '\'' && char_before(t, at).is_some_and(char::is_alphanumeric))
        {
            let level = escape_level(t, at);
            // Reads no further than the closing quote, since a long line can have many.
            let line = rest(t, after).char_indices().map(|(i, c)| (after + i, c)).take_while(|&(_, c)| c != '\n');
            let end = line.filter(|&(_, c)| c == close).map(|(i, _)| i).find(|&i| closes(t, i, level));
            self.quote = Some(Quote { start: after, end });
        }
    }

    fn name_start(&self, t: &str, dot: usize) -> usize {
        match &self.quote {
            Some(quote) if quote.start >= self.done => quote.start,
            _ => word_start(t, self.word.max(self.done), dot),
        }
    }

    /// The dot of the last document's extension in the open quote and the end of that extension. All of the text before it is
    /// one name, as in `"Client.ai Private Plan.pdf"`. A name that is hidden already does not count.
    fn last_in_quote(&self, masks: &Masks, t: &str) -> Option<(usize, usize)> {
        let quote = self.quote.as_ref().filter(|quote| quote.start >= self.done)?;
        let dots = part(t, quote.start, quote.end?).rmatch_indices('.').map(|(i, _)| quote.start + i);
        dots.filter_map(|dot| document_end(masks, t, dot).map(|end| (dot, end))).find(|&(dot, _)| !hidden_before(t, quote.start, dot))
    }
}

/// Where the extension of a document ends that starts with the dot at `dot`.
fn document_end(masks: &Masks, t: &str, dot: usize) -> Option<usize> {
    let end = run(t, dot + 1, |c| c.is_ascii_alphanumeric());
    let ends = !char_at(t, end).is_some_and(char::is_alphanumeric);
    (ends && masks.is_document(part(t, dot + 1, end))).then_some(end)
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
        if c == '.'
            && at >= reader.done
            && let Some(end) = document_end(masks, t, at)
        {
            let (dot, end) = reader.last_in_quote(masks, t).filter(|&(dot, _)| dot > at).unwrap_or((at, end));
            let start = reader.name_start(t, dot);
            // `https://example.ai` is a website that stays.
            let website = part(t, start, dot).starts_with("//");
            if start < dot && !website && !hidden_before(t, start, dot) && !masks.is_own(&folded(part(t, start, end))) {
                hide_names(masks, t, start, dot, &mut edits);
            }
            reader.done = end;
        }
        reader.read(t, at, c);
        at = next(t, at);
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
