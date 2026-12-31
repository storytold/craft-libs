//! Text in quotes in log lines, messages and panics.

use std::collections::HashMap;

use super::path::closing_quote;
use super::scan::{char_at, char_before, escape_level, folded, joins, line_end, next, part, rest};
use super::tables::{FOLDERS, OTHERS, QUOTED};
use super::{Masks, TextKind, is_mark};
use crate::text::{Edit, ReportText};

const GONE: &str = "\u{2026}";
const DATE_FORMAT: &[u8] = b"0000-00-00T00:00:00.000Z ";
pub(crate) const DATE_PREFIX_LEN: usize = DATE_FORMAT.len();
/// Line breaks that a value in single quotes or backticks can have. More of them are lines after a stray apostrophe.
const MOST_LINE_BREAKS: usize = 2;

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
        let found = ends.find(t, after, close, escape_level(t, at));
        at = hide_quote(masks, t, (c, after), found, kind, dated, &mut edits);
    }
    edits
}

fn hide_quote(
    masks: &Masks,
    t: &str,
    (open, start): (char, usize),
    found: Result<Closing, usize>,
    kind: TextKind,
    dated: bool,
    edits: &mut Vec<Edit>,
) -> usize {
    let light = matches!(open, '\'' | '`' | '\u{2018}');
    if let Ok(closing) = found {
        let content = part(t, start, closing.text_end);
        if !content.contains('\n') || (light && is_short_value(content, open, char_at(t, next(t, closing.quote)))) {
            if !may_stay(masks, content, kind) {
                edits.push(Edit::new(start..closing.text_end, GONE));
            }
            return next(t, closing.quote);
        }
    }
    if light {
        return start;
    }
    let end = match found {
        Ok(closing) => line_end(t, closing.quote),
        Err(record) if dated => record,
        Err(_) => line_end(t, start),
    };
    if end > start && part(t, start, end) != GONE {
        edits.push(Edit::new(start..end, GONE));
    }
    end
}

/// Whether text in light quotes that has line breaks is one value: it is short, and no other quote opens in it or at its end,
/// where `after` follows.
fn is_short_value(content: &str, open: char, after: Option<char>) -> bool {
    let opens_again = |(at, _)| !char_before(content, at).is_some_and(char::is_alphanumeric);
    let opens_at_end = content.ends_with(char::is_whitespace) && after.is_some_and(|c| c.is_alphanumeric() || matches!(c, '<' | '\u{2026}'));
    content.match_indices('\n').nth(MOST_LINE_BREAKS).is_none() && !opens_at_end && !content.match_indices(open).any(opens_again)
}

/// Where a quote closes.
#[derive(Clone, Copy)]
pub(super) struct Closing {
    /// The end of the text in the quotes. The backslashes that escape the closing quote come after it.
    pub(super) text_end: usize,
    /// The closing quote.
    pub(super) quote: usize,
}

/// Remembers the next close or record end for each kind of quote.
#[derive(Default)]
pub(super) struct QuoteEnds {
    ends: HashMap<(char, u32), Result<Closing, usize>>,
}

impl QuoteEnds {
    /// Finds the closing quote for one that opened at an [`escape_level`], or the end of its record if it is missing. Calls
    /// move forward through the text.
    pub(super) fn find(&mut self, t: &str, from: usize, close: char, level: u32) -> Result<Closing, usize> {
        let key = (close, level);
        if let Some(&end) = self.ends.get(&key)
            && from <= end.map_or_else(|record| record, |closing| closing.quote)
        {
            return end;
        }
        let end = find_end(t, from, close, level);
        self.ends.insert(key, end);
        end
    }
}

fn find_end(t: &str, from: usize, close: char, level: u32) -> Result<Closing, usize> {
    for (i, c) in rest(t, from).char_indices() {
        let at = from + i;
        if c == '\n' && starts_with_date(rest(t, at + 1)) {
            return Err(at);
        }
        if c == close && closes(t, at, level) {
            let backslashes = if c == '"' { (1 << level) - 1 } else { 0 };
            return Ok(Closing { text_end: at - backslashes, quote: at });
        }
    }
    Err(t.len())
}

/// Whether the quote at `at` closes one that opened at an [`escape_level`]. An apostrophe in a word closes nothing.
pub(super) fn closes(t: &str, at: usize, level: u32) -> bool {
    let after = char_at(t, next(t, at));
    match char_at(t, at) {
        Some('"') => escape_level(t, at) == level,
        Some('\'') => !after.is_some_and(char::is_alphanumeric),
        Some('\u{2019}') => !joins(char_before(t, at), after),
        _ => true,
    }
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
