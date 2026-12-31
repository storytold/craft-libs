//! Text in quotes in log lines, messages and panics.

use std::collections::HashMap;

use super::path::closing_quote;
use super::scan::{char_at, char_before, escaped, folded, line_end, next, part, rest};
use super::tables::{FOLDERS, OTHERS, QUOTED};
use super::{Masks, TextKind, is_mark};
use crate::text::{Edit, ReportText};

const GONE: &str = "\u{2026}";
const DATE_FORMAT: &[u8] = b"0000-00-00T00:00:00.000Z ";
pub(crate) const DATE_PREFIX_LEN: usize = DATE_FORMAT.len();

/// Text in quotes becomes `"…"`, unless it is a known word or has nothing left to hide.
pub(super) fn quoted(masks: &Masks, text: &ReportText, kind: TextKind) -> Vec<Edit> {
    let t = text.as_str();
    let dated = t.lines().any(starts_with_date);
    let mut edits = Vec::new();
    let mut at = 0;
    let mut ends = QuoteEnds::default();
    while let Some(c) = char_at(t, at) {
        let after = next(t, at);
        let opens = closing_quote(c).filter(|_| c != '\'' || !char_before(t, at).is_some_and(char::is_alphanumeric));
        let Some(close) = opens else {
            at = after;
            continue;
        };
        let nested = escaped(t, at);
        let found = ends.find(t, after, close, nested);
        at = hide_quote(masks, t, (c, after), found, kind, dated, &mut edits);
    }
    edits
}

fn hide_quote(
    masks: &Masks,
    t: &str,
    (open, start): (char, usize),
    found: Result<usize, usize>,
    kind: TextKind,
    dated: bool,
    edits: &mut Vec<Edit>,
) -> usize {
    if let Ok(end) = found {
        let content = part(t, start, end);
        if !content.contains('\n') {
            if !may_stay(masks, content, kind) {
                edits.push(Edit::new(start..end, GONE));
            }
            return next(t, end);
        }
    }
    if matches!(open, '\'' | '`' | '\u{2018}') {
        return start;
    }
    let end = match found {
        Ok(close) => line_end(t, close),
        Err(record) if dated => record,
        Err(_) => line_end(t, start),
    };
    if end > start && part(t, start, end) != GONE {
        edits.push(Edit::new(start..end, GONE));
    }
    end
}

/// Remembers the next close or record end for each kind of quote.
#[derive(Default)]
pub(super) struct QuoteEnds {
    ends: HashMap<(char, bool), Result<usize, usize>>,
}

impl QuoteEnds {
    /// Finds the closing quote, or the end of its record if it is missing. Calls move forward through the text.
    pub(super) fn find(&mut self, t: &str, from: usize, close: char, nested: bool) -> Result<usize, usize> {
        let key = (close, nested);
        if let Some(&end) = self.ends.get(&key)
            && from <= end.unwrap_or_else(|record| record)
        {
            return end;
        }
        let end = find_end(t, from, close, nested);
        self.ends.insert(key, end);
        end
    }
}

fn find_end(t: &str, from: usize, close: char, nested: bool) -> Result<usize, usize> {
    for (i, c) in rest(t, from).char_indices() {
        let at = from + i;
        if c == '\n' && starts_with_date(rest(t, at + 1)) {
            return Err(at);
        }
        if c == close
            && match c {
                '"' => nested || !escaped(t, at),
                '\'' => !char_at(t, at + 1).is_some_and(char::is_alphanumeric),
                _ => true,
            }
        {
            return Ok(at);
        }
    }
    Err(t.len())
}

/// Whether a line is the first of a log record, as `craft_platform::logs` writes it.
pub(crate) fn starts_with_date(line: &str) -> bool {
    starts_with_date_bytes(line.as_bytes())
}

pub(crate) fn starts_with_date_bytes(line: &[u8]) -> bool {
    line.get(..DATE_PREFIX_LEN)
        .is_some_and(|prefix| prefix.iter().zip(DATE_FORMAT).all(|(&byte, &want)| if want == b'0' { byte.is_ascii_digit() } else { byte == want }))
}

fn may_stay(masks: &Masks, content: &str, kind: TextKind) -> bool {
    let plain = folded(content);
    if content.trim().is_empty() || content == GONE || QUOTED.contains(&plain.as_str()) {
        return true;
    }
    (kind == TextKind::Message && masks.quoted.contains(&plain)) || masked_whole(masks, content)
}

/// Whether the other masks left only marks, folders that everybody has and an extension.
fn masked_whole(masks: &Masks, content: &str) -> bool {
    let mut marks = 0;
    let clean = content.split(['/', '\\']).filter(|name| !name.is_empty()).all(|name| {
        let stem = match name.rfind('>') {
            Some(end) => part(name, 0, end + 1),
            None => name,
        };
        let extension = rest(name, stem.len()).trim_start_matches('.').to_ascii_lowercase();
        let ends = extension.is_empty() || masks.is_document(&extension) || OTHERS.contains(&extension.as_str());
        let mark = is_mark(stem) && ends;
        marks += usize::from(mark);
        mark || FOLDERS.contains(&folded(name).as_str()) || (name.len() == 2 && name.ends_with(':'))
    });
    clean && marks > 0
}
