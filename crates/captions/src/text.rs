//! Caption text helpers shared by the writers.

/// The named entities cue text may carry, as a WebVTT import keeps them.
const ENTITIES: [(&str, char); 8] =
    [("amp;", '&'), ("lt;", '<'), ("gt;", '>'), ("nbsp;", '\u{a0}'), ("quot;", '"'), ("apos;", '\''), ("lrm;", '\u{200e}'), ("rlm;", '\u{200f}')];

/// The entity at the start of `s`, as the character it names and its length in bytes. Cue text
/// keeps a literal `<` or `&` as `&lt;` / `&amp;` (as a WebVTT import keeps its entities) so that
/// its style tags stay tags; plain text and the writers decode them here.
pub fn entity_at(s: &str) -> Option<(char, usize)> {
    let rest = s.strip_prefix('&')?;
    ENTITIES.iter().find(|(name, _)| rest.starts_with(name)).map(|(name, ch)| (*ch, name.len() + 1))
}

/// `s` with its entities decoded and its tags kept: for a format that has tags but no entities.
pub fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(ch) = rest.chars().next() {
        if let Some((decoded, len)) = entity_at(rest) {
            out.push(decoded);
            rest = rest.get(len..).unwrap_or("");
        } else {
            out.push(ch);
            rest = rest.get(ch.len_utf8()..).unwrap_or("");
        }
    }
    out
}

/// Strip `<…>` tags and decode the common HTML/WebVTT entities.
pub fn plain_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '<' => {
                // A tag runs to the next '>'.  Scan forward once; preserving an unterminated
                // tag as literal text must not rescan every later opening bracket.
                let mut literal = String::new();
                let mut closed = false;
                for next in chars.by_ref() {
                    if next == '>' {
                        closed = true;
                        break;
                    }
                    literal.push(next);
                }
                if !closed {
                    out.push('<');
                    out.push_str(&literal);
                }
            }
            '{' if chars.peek() == Some(&'\\') => {
                // SSA-style override blocks some SRT files carry: {\an8}
                let mut literal = String::new();
                let mut closed = false;
                for next in chars.by_ref() {
                    if next == '}' {
                        closed = true;
                        break;
                    }
                    literal.push(next);
                }
                if !closed {
                    out.push('{');
                    out.push_str(&literal);
                }
            }
            '&' => {
                let rest: String = std::iter::once('&').chain(chars.clone().take(8)).collect();
                if let Some((ch, len)) = entity_at(&rest) {
                    for _ in 1..len {
                        chars.next();
                    }
                    out.push(ch);
                } else {
                    out.push('&');
                }
            }
            '\r' => {}
            _ => out.push(c),
        }
    }
    out
}

/// The WebVTT tag at the start of `s`, which a WebVTT import keeps in the cue text: its length in
/// bytes, whether it closes, and its name (empty for a time stamp such as `<00:00:01.500>`). A tag
/// may carry classes (`<c.red>`, `<b.loud>`), and `<v>` and `<lang>` an annotation (`<v Bob>`).
/// Text such as `a<b and c>d` is not one.
pub(crate) fn webvtt_tag(s: &str) -> Option<(usize, bool, &str)> {
    let rest = s.strip_prefix('<')?;
    let end = rest.find(['<', '>', '\n'])?;
    let (tag, after) = rest.split_at(end);
    if !after.starts_with('>') {
        return None;
    }
    let len = end + 2;
    if is_time_stamp(tag) {
        return Some((len, false, ""));
    }
    let (closing, tag) = tag.strip_prefix('/').map_or((false, tag), |t| (true, t));
    let (head, annotation) = tag.split_once([' ', '\t']).unwrap_or((tag, ""));
    let name = head.split('.').next().unwrap_or_default();
    let known = match name {
        "v" | "lang" => true,
        "c" | "b" | "i" | "u" | "ruby" | "rt" => annotation.trim().is_empty(),
        _ => false,
    };
    known.then_some((len, closing, name))
}

/// Whether `tag` is a WebVTT time stamp, `[hh:]mm:ss.ttt`: "<1:2>" is text.
fn is_time_stamp(tag: &str) -> bool {
    let Some((clock, ms)) = tag.split_once('.') else { return false };
    let mut parts = clock.rsplit(':');
    ms.len() == 3
        && parts.next().is_some_and(|s| s.len() == 2)
        && parts.next().is_some_and(|m| m.len() == 2)
        && parts.next().is_none_or(|h| h.len() >= 2)
        && crate::parse_clock(tag).is_some()
}

/// The length of the SSA override block at the start of `s` (`{\an8}`), which some SubRip files
/// carry and an import keeps. One of its codes has a value; `{\alpha}` is text.
pub(crate) fn override_block(s: &str) -> Option<usize> {
    let rest = s.strip_prefix("{\\")?;
    let end = rest.find(['{', '}', '\n', '\r'])?;
    let (block, after) = rest.split_at(end);
    let has_value = |code: &str| {
        let value = code.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start_matches(|c: char| c.is_ascii_alphabetic());
        value.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '&' | '(' | '-'))
    };
    (after.starts_with('}') && block.split('\\').any(has_value)).then_some(end + 3)
}

use crate::time::{TICKS_PER_SECOND, Tick};
use crate::{Cue, Document, TICKS_PER_MS};

/// How long the last cue of a format that gives only start times lasts: such a file says when a
/// caption appears, and the next one ends it.
pub(crate) const LAST_CUE: Tick = Tick(4 * TICKS_PER_SECOND);

/// `start + LAST_CUE`, not overflowing.
pub(crate) fn last_cue_end(start: Tick) -> Tick {
    Tick(start.0.saturating_add(LAST_CUE.0))
}

/// Milliseconds as a time.
pub(crate) fn ms_to_tick(ms: i64) -> Tick {
    Tick(ms.saturating_mul(TICKS_PER_MS))
}

/// A time in whole milliseconds, rounded to the nearest; negative times read as zero.
pub(crate) fn tick_to_ms(t: Tick) -> i64 {
    round_ticks(t, TICKS_PER_MS)
}

/// A time in whole units of `per` ticks, rounded half up; negative times read as zero.
pub(crate) fn round_ticks(t: Tick, per: i64) -> i64 {
    let per = i128::from(per);
    ((i128::from(t.0.max(0)) + per / 2) / per) as i64
}

/// A decimal number of at most nine digits (so that times built from it cannot overflow).
pub(crate) fn number(s: &str) -> Option<i64> {
    if s.is_empty() || s.len() > 9 || !s.bytes().all(|b| b.is_ascii_digit()) { None } else { s.parse().ok() }
}

/// Plain text as cue text: a literal `&` or `<` becomes an entity so that it is not read as markup.
pub(crate) fn escape_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            _ => out.push(c),
        }
    }
    out
}

/// The cue's text as plain lines (tags gone, entities decoded, empty lines dropped).
pub(crate) fn plain_lines(text: &str) -> Vec<String> {
    text.lines().map(plain_text).map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
}

/// The style a whole line of cue text carries: `<i>`, `<b>` and `<u>` around all of it.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct LineStyle {
    pub italic: bool,
    pub bold: bool,
    pub underline: bool,
}

/// The style that wraps the whole of `line`, and the line without it. `<i>a</i> b <i>c</i>` is not
/// italic as a whole.
pub(crate) fn whole_line_style(line: &str) -> (LineStyle, &str) {
    let mut style = LineStyle::default();
    let mut rest = line.trim();
    loop {
        let mut changed = false;
        for (open, close, flag) in [("<i>", "</i>", 0), ("<b>", "</b>", 1), ("<u>", "</u>", 2)] {
            if let Some(inner) = rest.strip_prefix(open).and_then(|r| r.strip_suffix(close))
                && !inner.contains(open)
                && !inner.contains(close)
            {
                match flag {
                    0 => style.italic = true,
                    1 => style.bold = true,
                    _ => style.underline = true,
                }
                rest = inner.trim();
                changed = true;
            }
        }
        if !changed {
            return (style, rest);
        }
    }
}

/// Cue text from a line's style and its (already escaped) text.
pub(crate) fn wrap_style(style: LineStyle, color: Option<&str>, text: &str) -> String {
    let mut out = text.to_string();
    for (on, tag) in [(style.underline, "u"), (style.bold, "b"), (style.italic, "i")] {
        if on {
            out = format!("<{tag}>{out}</{tag}>");
        }
    }
    match color {
        Some(c) => format!("<font color=\"{c}\">{out}</font>"),
        None => out,
    }
}

/// The cues of `doc` in time order with no overlaps, for a format that holds one caption at a time.
pub(crate) fn sequential(doc: &Document) -> Vec<Cue> {
    let mut copy = Document { cues: doc.cues.clone(), ..Default::default() };
    copy.normalize();
    copy.cues
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain() {
        assert_eq!(plain_text("<i>Hello</i> &amp; <b>bye</b>"), "Hello & bye");
        assert_eq!(plain_text("{\\an8}Top"), "Top");
        assert_eq!(plain_text("a < b"), "a < b");
        assert_eq!(plain_text("<v Bob>Hi</v>"), "Hi");
    }

    #[test]
    fn round_ticks_reads_negative_times_as_zero() {
        let ds = TICKS_PER_SECOND / 10;
        assert_eq!(round_ticks(Tick(-1), ds), 0);
        assert_eq!(round_ticks(Tick(-ds), ds), 0);
        assert_eq!(round_ticks(Tick(i64::MIN), TICKS_PER_MS), 0);
        let up = i64::from(i64::MAX % ds >= ds / 2);
        assert_eq!(round_ticks(Tick(i64::MAX), ds), i64::MAX / ds + up);
    }

    #[test]
    fn malformed_caption_markup_is_preserved_without_repeated_suffix_scans() {
        let angle = "<".repeat(10_000);
        let ssa = format!("{{\\{}", "{".repeat(10_000));
        assert_eq!(plain_text(&angle), angle);
        assert_eq!(plain_text(&ssa), ssa);
    }

    #[test]
    fn entities() {
        assert_eq!(entity_at("&lt;b"), Some(('<', 4)));
        assert_eq!(entity_at("&eacute;"), None);
        assert_eq!(entity_at("&"), None);
        assert_eq!(decode_entities("1 &lt; 2 &amp; <i>x</i> &#60; &"), "1 < 2 & <i>x</i> &#60; &");
    }
}
