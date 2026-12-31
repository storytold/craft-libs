//! Text in quotes in log lines, messages and panics.

use super::path::closing_quote;
use super::scan::{char_at, char_before, escaped, folded, line_end, next, part, rest};
use super::tables::{FOLDERS, OTHERS, QUOTED};
use super::{Masks, TextKind, is_mark};
use crate::text::{Edit, ReportText};

const GONE: &str = "\u{2026}";

/// Text in quotes becomes `"…"`, unless it is a known word or has nothing left to hide.
pub(super) fn quoted(masks: &Masks, text: &ReportText, kind: TextKind) -> Vec<Edit> {
    let t = text.as_str();
    let dated = t.lines().any(starts_with_date);
    let mut edits = Vec::new();
    let mut at = 0;
    while let Some(c) = char_at(t, at) {
        let after = next(t, at);
        let opens = closing_quote(c).filter(|_| c != '\'' || !char_before(t, at).is_some_and(char::is_alphanumeric));
        let Some(close) = opens else {
            at = after;
            continue;
        };
        let nested = escaped(t, at);
        if let Some(end) = closing(t, after, close, nested) {
            if !may_stay(masks, part(t, after, end), kind) {
                edits.push(Edit::new(after..end, GONE));
            }
            at = next(t, end);
        } else if matches!(c, '\'' | '`' | '\u{2018}') {
            // An apostrophe.
            at = after;
        } else {
            let line = line_end(t, after);
            let end = multiline_end(t, line, close, nested).unwrap_or_else(|record| if dated { record } else { line });
            if part(t, after, end) != GONE && end > after {
                edits.push(Edit::new(after..end, GONE));
            }
            at = end;
        }
    }
    edits
}

/// Where the quote closes on this line.
pub(super) fn closing(t: &str, from: usize, close: char, nested: bool) -> Option<usize> {
    rest(t, from).char_indices().take_while(|&(_, c)| c != '\n').find_map(|(i, c)| {
        let at = from + i;
        let closes = match c {
            _ if c != close => false,
            '"' => nested || !escaped(t, at),
            '\'' => !char_at(t, at + 1).is_some_and(char::is_alphanumeric),
            _ => true,
        };
        closes.then_some(at)
    })
}

/// Finds the end of the closing line, or the record end if the quote is missing.
fn multiline_end(t: &str, line: usize, close: char, nested: bool) -> Result<usize, usize> {
    let mut end = line;
    while end < t.len() {
        if starts_with_date(rest(t, end + 1)) {
            break;
        }
        if let Some(close) = closing(t, end + 1, close, nested) {
            return Ok(line_end(t, close));
        }
        end = line_end(t, end + 1);
    }
    Err(end)
}

/// Whether a line is the first of a log record, as `craft_platform::logs` writes it.
pub(crate) fn starts_with_date(line: &str) -> bool {
    const FORMAT: &[u8] = b"0000-00-00T00:00:00.000Z ";
    line.as_bytes()
        .get(..FORMAT.len())
        .is_some_and(|prefix| prefix.iter().zip(FORMAT).all(|(&byte, &want)| if want == b'0' { byte.is_ascii_digit() } else { byte == want }))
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
