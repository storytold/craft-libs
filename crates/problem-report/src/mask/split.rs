//! Keys and quoted values that the cut of a log without dates divides. One of their ends is missing, so no mask finds them.

use std::collections::{HashMap, HashSet};

use super::path::closing_quote;
use super::scan::{before, char_at, char_before, escape_level, joins, line_end, next, rest};

/// Bytes beside the cut in which a divided value is looked for. A private key of 16,384 bits has fewer in PEM.
const LONGEST: usize = 16 * 1024;

const KEY_START: &str = "-----BEGIN ";
const KEY_END: &str = "-----END ";

/// Which end of a quoted value a quote can be, by the characters beside it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Opens,
    Closes,
    Either,
}

struct Mark {
    /// The character that closes this kind of quote.
    kind: char,
    side: Side,
    level: u32,
}

impl Mark {
    /// What the two quotes around a value have in common. Only `"` is escaped in a value.
    fn key(&self) -> (char, u32) {
        (self.kind, if self.kind == '"' { self.level } else { 0 })
    }
}

/// How many bytes of `head`, which ends where a log was cut, come before a value that the cut divides. The line in which the
/// value opens stays when a mask hides the rest of that line. None does after a single quote or a backtick.
pub(crate) fn whole_head(head: &[u8]) -> usize {
    let far = head.get(..head.len().saturating_sub(LONGEST)).unwrap_or_default();
    let start = far.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    let near = head.get(start..).unwrap_or_default();
    let text = String::from_utf8_lossy(near);
    let lines = still_open(&text).into_iter().map(|(at, light)| before(&text, at).matches('\n').count() + usize::from(!light)).min();
    lines.map_or(head.len(), |lines| start + bytes_of_lines(near, lines))
}

/// How many bytes at the start of `tail`, which starts where a log was cut, can belong to a value that the cut divides.
pub(crate) fn divided_tail(tail: &[u8]) -> usize {
    let near = tail.get(..line_after(tail, LONGEST)).unwrap_or_default();
    let text = String::from_utf8_lossy(near);
    let end = open_before(&text);
    bytes_of_lines(near, before(&text, end).split_inclusive('\n').count())
}

/// Where the line after the one that holds `at` starts.
fn line_after(text: &[u8], at: usize) -> usize {
    text.iter().skip(at).position(|&b| b == b'\n').map_or(text.len(), |i| at + i + 1)
}

/// The bytes of the first `lines` lines, which are the same before and after a lossy conversion.
fn bytes_of_lines(text: &[u8], lines: usize) -> usize {
    text.split_inclusive(|&b| b == b'\n').take(lines).map(<[u8]>::len).sum()
}

/// Whether a sign that a value can start with also stands after the closing quote of one.
fn can_follow_value(c: char) -> bool {
    matches!(c, ':' | '.' | '!' | '?' | '>' | '<' | '|' | '=' | '+' | '*' | '"' | '\'' | '`' | '\u{2026}' | '\u{201d}' | '\u{2019}' | '\u{bb}')
}

fn mark(text: &str, at: usize, c: char) -> Option<Mark> {
    let closing = matches!(c, '\u{201d}' | '\u{2019}' | '\u{bb}' | '\u{300d}' | '\u{300f}');
    let kind = closing_quote(c).or_else(|| closing.then_some(c))?;
    let after = char_at(text, next(text, at));
    if matches!(c, '\'' | '\u{2019}') && joins(char_before(text, at), after) {
        return None;
    }
    let side = if closing {
        Side::Closes
    } else if kind != c {
        Side::Opens
    } else {
        let left = before(text, at).trim_end_matches('\\').chars().next_back();
        let from_left = left.is_none_or(|c| c.is_whitespace() || matches!(c, '=' | ':' | '(' | '[' | '{' | '<' | ',' | ';' | '|' | '&' | '/'));
        let into_right = after.is_some_and(|c| !c.is_whitespace() && !matches!(c, ',' | ';' | ')' | ']' | '}' | '&'));
        // `more ": failed` ends a value, and ` ".ai"` is one. After `=` or a bracket, as in `db=":memory:"`, a value starts.
        let ends_left = left.is_none_or(|c| c.is_whitespace() || matches!(c, ',' | ';' | '|' | '&' | '/'));
        let unclear = ends_left && after.is_some_and(can_follow_value);
        match (from_left, into_right) {
            (true, true) if unclear => Side::Either,
            (true, true) => Side::Opens,
            (false, false) => Side::Closes,
            _ => Side::Either,
        }
    };
    Some(Mark { kind, side, level: escape_level(text, at) })
}

/// Where each value opens that does not close in `text`, and whether it opens with a single quote or a backtick.
fn still_open(text: &str) -> Vec<(usize, bool)> {
    let mut open: HashMap<char, (usize, u32)> = HashMap::new();
    let mut key = None;
    for (at, c) in text.char_indices() {
        if rest(text, at).starts_with(KEY_START) {
            key = Some(at);
        } else if rest(text, at).starts_with(KEY_END) {
            key = None;
        }
        let Some(mark) = mark(text, at, c) else { continue };
        match open.get(&mark.kind) {
            // A mark such as `"` closes on either side, and `“` only opens.
            Some(&(_, level)) if (mark.kind == c) && (c != '"' || mark.level == level) => {
                open.remove(&mark.kind);
            }
            None if mark.side != Side::Closes => {
                open.insert(mark.kind, (at, mark.level));
            }
            _ => {}
        }
    }
    let quotes = open.into_iter().map(|(kind, (at, _))| (at, matches!(kind, '\'' | '`' | '\u{2019}')));
    quotes.chain(key.map(|at| (at, false))).collect()
}

/// Whether the next quote like the one at `at` is on the same line and can only close, as in `status=" ready"`. One on a later
/// line can be a sign of another text, such as `5" wide`, so a value with a line break goes too.
fn closes_on_line(text: &str, at: usize, opening: &Mark) -> bool {
    let from = next(text, at);
    let line = rest(text, from).char_indices().take_while(|&(_, c)| c != '\n');
    let mut marks = line.filter_map(|(i, c)| mark(text, from + i, c)).filter(|mark| mark.key() == opening.key());
    marks.next().is_some_and(|mark| mark.side == Side::Closes)
}

/// Where the lines end that hold the rest of values that opened before `text`.
fn open_before(text: &str) -> usize {
    let mut end = 0;
    let mut at = 0;
    let mut opened: HashSet<(char, u32)> = HashSet::new();
    let mut key = false;
    while let Some(c) = char_at(text, at) {
        let divided = if rest(text, at).starts_with(KEY_START) {
            key = true;
            false
        } else if rest(text, at).starts_with(KEY_END) {
            !key
        } else {
            mark(text, at, c).is_some_and(|mark| {
                let known = opened.contains(&mark.key());
                let opens = mark.side == Side::Opens || (!known && mark.side == Side::Either && closes_on_line(text, at, &mark));
                if opens {
                    opened.insert(mark.key());
                }
                !known && !opens
            })
        };
        if divided {
            // What opened on these lines goes with them.
            end = (line_end(text, at) + 1).min(text.len());
            at = end;
            opened.clear();
            key = false;
        } else {
            at = next(text, at);
        }
    }
    end
}
