//! Matching a filled-in English message against `@msg` and `@msgplural` templates.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

/// How deep placeholder values that are messages themselves are translated. The status bar's line
/// for an EPS file that can't be opened has five levels: the open error, the loader's error, the
/// reader's error, the PostScript error and its meaning.
pub(crate) const MESSAGE_DEPTH: usize = 5;

/// Messages longer than this are shown as they are (template matching backtracks).
pub(crate) const MAX_MESSAGE_LEN: usize = 2000;

/// Stands in for the value `message_keeping` shows as it is while the text around it is translated.
pub(crate) const KEPT_VALUE: char = '\u{FFFC}';

/// What a [`crate::I18n::message_with`] hook sees of the matched template.
#[derive(Clone, Copy, Debug)]
pub struct MessageMatch<'a> {
    /// The English template that matched.
    pub english: &'a str,
    /// The captured values, as (key, value) pairs.
    pub captures: &'a [(&'a str, &'a str)],
}

/// A piece of a message template: literal text or a `{name}` placeholder.
#[derive(Debug)]
pub(crate) enum Piece {
    Text(String),
    Hole(String),
}

/// A message template (`Couldn't open {name}: {e}`) and its translation: one form for `@msg`, the
/// plural forms for `@msgplural`.
#[derive(Debug)]
pub(crate) struct Template {
    pieces: Vec<Piece>,
    /// Bytes of literal text: a template with more of it is the more specific match.
    literal: usize,
    /// The English text the template was parsed from.
    pub english: String,
    pub forms: Vec<String>,
    /// A `@msgplural` form: its `{n}` matches only a count.
    counted: bool,
}

impl Template {
    /// `None` for a template that can't be matched reliably: no literal text, or two placeholders
    /// in a row. `{{` and `}}` are a literal `{` and `}`, as in a Rust format string, and so is a
    /// `{` with no `}` after it.
    pub fn parse(source: &str, forms: Vec<String>, counted: bool) -> Option<Template> {
        let mut pieces = Vec::new();
        let mut text = String::new();
        let mut rest = source;
        while let Some(a) = rest.find(['{', '}']) {
            text.push_str(rest.get(..a)?);
            let after = rest.get(a + 1..)?;
            let brace = if rest.get(a..)?.starts_with('{') { '{' } else { '}' };
            if let Some(escaped) = after.strip_prefix(brace) {
                text.push(brace);
                rest = escaped;
                continue;
            }
            if brace == '}' {
                text.push('}');
                rest = after;
                continue;
            }
            let Some(b) = after.find('}') else {
                text.push('{');
                rest = after;
                continue;
            };
            if !text.is_empty() {
                pieces.push(Piece::Text(std::mem::take(&mut text)));
            } else if matches!(pieces.last(), Some(Piece::Hole(_))) {
                return None;
            }
            pieces.push(Piece::Hole(after.get(..b)?.to_string()));
            rest = after.get(b + 1..)?;
        }
        text.push_str(rest);
        if !text.is_empty() {
            pieces.push(Piece::Text(text));
        }
        let literal = pieces.iter().map(|p| if let Piece::Text(t) = p { t.len() } else { 0 }).sum();
        (literal > 0).then_some(Template { pieces, literal, english: source.to_string(), forms, counted })
    }

    /// The message text a template without placeholders stands for (`{{` read as `{`): such a row
    /// is an exact one.
    pub fn exact_key(&self) -> Option<String> {
        match self.pieces.as_slice() {
            [Piece::Text(text)] => Some(text.clone()),
            _ => None,
        }
    }

    /// The placeholder values if `s` is an instance of this template.
    pub fn captures<'a>(&'a self, s: &'a str) -> Option<Vec<(&'a str, &'a str)>> {
        let mut out = Vec::new();
        match_pieces(&self.pieces, s, self.counted, &mut out, None).then_some(out)
    }

    /// [`Template::captures`] for a template that starts with a literal `[` and a placeholder
    /// whose value is an index of ASCII digits, such as ``[{j}] `{_1}`: {why}``. A JSON array such
    /// as ``["] `x`: b"]`` fits that template's text, but not its index.
    pub fn indexed_captures<'a>(&'a self, s: &'a str) -> Option<Vec<(&'a str, &'a str)>> {
        let [Piece::Text(open), Piece::Hole(index), ..] = self.pieces.as_slice() else { return None };
        if open != "[" {
            return None;
        }
        let captures = self.captures(s)?;
        captures.iter().any(|(k, v)| *k == index.as_str() && v.bytes().all(|b| b.is_ascii_digit())).then_some(captures)
    }
}

/// Add `template` to `templates`, replacing an earlier one with the same English text (an app row
/// over a shared one).
pub(crate) fn insert_template(templates: &mut Vec<Template>, template: Template) {
    templates.retain(|t| !(t.english == template.english && t.counted == template.counted));
    templates.push(template);
}

/// Order templates most specific first: those that start with text before those that start with a
/// placeholder, so `plug-in manifest: {0}` wins over `{_1} is {_2} bytes` for a message it wraps;
/// then the longest text before the first placeholder; then the most literal text, so
/// `Couldn't open {name}: {e}` wins over `{path}: {e}`. The sort is stable: ties keep catalog order.
pub(crate) fn sort_templates(templates: &mut [Template]) {
    templates.sort_by_key(|t| {
        let lead = if let Some(Piece::Text(text)) = t.pieces.first() { text.len() } else { 0 };
        (matches!(t.pieces.first(), Some(Piece::Hole(_))), Reverse(lead), Reverse(t.literal))
    });
}

type FailedState<'p, 'a> = (usize, usize, Vec<(&'p str, &'a str)>);

/// A suspended placeholder search. Candidates are visited in the same order as the recursive
/// matcher, and captures are restored to `capture_len` before each candidate.
struct SearchFrame<'p, 'a> {
    index: usize,
    remaining: &'a str,
    capture_len: usize,
    cursor: Option<usize>,
    empty_pending: bool,
    state: FailedState<'p, 'a>,
}

impl<'p, 'a> SearchFrame<'p, 'a> {
    fn next_candidate(&mut self, pieces: &'p [Piece], counted: bool, earlier: Option<&str>) -> Option<(&'a str, &'a str)> {
        let Piece::Hole(name) = pieces.get(self.index)? else { return None };
        let fits = |value: &str| (!(counted && name == "n") || value.parse::<u64>().is_ok()) && earlier.is_none_or(|old| old == value);
        let Some(next) = pieces.get(self.index + 1) else {
            self.cursor.take()?;
            return (!self.remaining.is_empty() && fits(self.remaining)).then_some((self.remaining, ""));
        };
        let Piece::Text(next) = next else { return None };
        if std::mem::take(&mut self.empty_pending)
            && fits("")
            && let Some(tail) = self.remaining.strip_prefix(next.as_str())
        {
            return Some(("", tail));
        }
        while let Some(from) = self.cursor {
            let Some(at) = self.remaining.get(from..).and_then(|tail| tail.find(next.as_str())).map(|i| i + from) else {
                self.cursor = None;
                break;
            };
            self.cursor = Some(at + next.chars().next()?.len_utf8());
            let (value, tail) = (self.remaining.get(..at)?, self.remaining.get(at + next.len()..)?);
            if fits(value) {
                return Some((value, tail));
            }
        }
        None
    }
}

#[derive(Default)]
struct SearchStats {
    #[cfg(test)]
    states: usize,
    #[cfg(test)]
    transitions: usize,
}

fn match_pieces<'p, 'a>(pieces: &'p [Piece], s: &'a str, counted: bool, out: &mut Vec<(&'p str, &'a str)>, before: Option<char>) -> bool {
    search(pieces, s, counted, out, before, &mut SearchStats::default())
}

/// Memoize failures by position and the bindings that can still be referenced. A unique
/// placeholder therefore adds no binding to the key. An explicit stack bounds call-stack use.
fn search<'p, 'a>(
    pieces: &'p [Piece],
    s: &'a str,
    counted: bool,
    out: &mut Vec<(&'p str, &'a str)>,
    before: Option<char>,
    _stats: &mut SearchStats,
) -> bool {
    if let Some(Piece::Text(prefix)) = pieces.first()
        && !s.starts_with(prefix)
    {
        return false;
    }
    // A final repeated hole must end the input and have occurred earlier as well.
    if let Some((Piece::Hole(last), preceding)) = pieces.split_last()
        && preceding.iter().any(|piece| matches!(piece, Piece::Hole(name) if name == last))
    {
        let Some((at, final_char)) = s.char_indices().next_back() else { return false };
        if !s.get(..at).is_some_and(|earlier| earlier.contains(final_char)) {
            return false;
        }
    }
    // Every literal must occur in order, even when placeholders have repeated names.
    // Reject impossible literal sequences before exploring any bindings.
    let mut literals_remaining = s;
    for piece in pieces {
        if let Piece::Text(text) = piece {
            let Some(at) = literals_remaining.find(text.as_str()) else { return false };
            let Some(tail) = literals_remaining.get(at + text.len()..) else { return false };
            literals_remaining = tail;
        }
    }
    let mut uses = HashMap::new();
    for (index, piece) in pieces.iter().enumerate() {
        if let Piece::Hole(name) = piece {
            let entry = uses.entry(name.as_str()).or_insert((index, 0usize));
            *entry = (index, entry.1 + 1);
        }
    }
    // Each character contributed by a repeated hole occurs a multiple of the
    // greatest common divisor of the hole occurrence counts.
    let divisor = uses.values().fold(0, |mut a, &(_, mut b)| {
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a
    });
    if divisor > 1 {
        let mut counts = HashMap::new();
        for ch in s.chars() {
            *counts.entry(ch).or_insert(0usize) += 1;
        }
        for piece in pieces {
            if let Piece::Text(text) = piece {
                for ch in text.chars() {
                    let Some(count) = counts.get_mut(&ch) else { return false };
                    let Some(rest) = count.checked_sub(1) else { return false };
                    *count = rest;
                }
            }
        }
        if counts.values().any(|count| count % divisor != 0) {
            return false;
        }
    }
    let mut failed = HashSet::new();
    let mut stack: Vec<SearchFrame<'p, 'a>> = Vec::new();
    let mut pending = Some((0, s, before));
    loop {
        if let Some((mut index, mut remaining, mut previous)) = pending.take() {
            while let Some(Piece::Text(text)) = pieces.get(index) {
                let Some(tail) = remaining.strip_prefix(text.as_str()) else { break };
                remaining = tail;
                previous = text.chars().last();
                index += 1;
            }
            if index == pieces.len() && remaining.is_empty() {
                return true;
            }
            if let Some(Piece::Hole(_)) = pieces.get(index) {
                let bindings = out.iter().copied().filter(|(name, _)| uses.get(name).is_some_and(|(last, _)| *last >= index)).collect();
                let state = (index, remaining.len(), bindings);
                if !failed.contains(&state) {
                    let next = pieces.get(index + 1);
                    let empty_pending =
                        previous.is_some_and(|q| matches!(q, '\'' | '"' | '`') && matches!(next, Some(Piece::Text(text)) if text.starts_with(q)));
                    stack.push(SearchFrame {
                        index,
                        remaining,
                        capture_len: out.len(),
                        cursor: remaining.chars().next().map(char::len_utf8).or(Some(0)),
                        empty_pending,
                        state,
                    });
                    #[cfg(test)]
                    {
                        _stats.states += 1;
                    }
                }
            }
        }
        let Some(frame) = stack.last_mut() else { return false };
        out.truncate(frame.capture_len);
        let Some(Piece::Hole(name)) = pieces.get(frame.index) else { return false };
        let earlier = out.iter().find(|(key, _)| *key == name).map(|&(_, value)| value);
        if let Some((value, tail)) = frame.next_candidate(pieces, counted, earlier) {
            #[cfg(test)]
            {
                _stats.transitions += 1;
            }
            out.push((name.as_str(), value));
            let next_index = frame.index + if matches!(pieces.get(frame.index + 1), Some(Piece::Text(_))) { 2 } else { 1 };
            let previous = match pieces.get(frame.index + 1) {
                Some(Piece::Text(text)) => text.chars().last(),
                _ => None,
            };
            pending = Some((next_index, tail, previous));
        } else if let Some(frame) = stack.pop() {
            failed.insert(frame.state);
        }
    }
}

/// Match `s` against `pieces`, a placeholder taking the shortest non-empty text that lets the rest
/// match (the last one takes what remains). A placeholder between two of the same quote (`'{key}'`,
/// `"{key}"` or `` `{key}` ``) may also take no text, as for a property named by the empty string.
/// With `counted`, `{n}` takes only a count. A placeholder that occurs twice takes the same text
/// both times. `before` is the last character of the text piece before `pieces`.
#[cfg(test)]
fn legacy_match_pieces<'p, 'a>(pieces: &'p [Piece], s: &'a str, counted: bool, out: &mut Vec<(&'p str, &'a str)>, before: Option<char>) -> bool {
    let Some((first, rest)) = pieces.split_first() else { return s.is_empty() };
    match first {
        Piece::Text(t) => s.strip_prefix(t.as_str()).is_some_and(|tail| legacy_match_pieces(rest, tail, counted, out, t.chars().last())),
        Piece::Hole(name) => {
            let earlier = out.iter().find(|(n, _)| *n == name.as_str()).map(|&(_, v)| v);
            let fits = |value: &str| (!(counted && name == "n") || value.parse::<u64>().is_ok()) && earlier.is_none_or(|e| e == value);
            let Some((next, after)) = rest.split_first() else {
                if s.is_empty() || !fits(s) {
                    return false;
                }
                out.push((name.as_str(), s));
                return true;
            };
            let Piece::Text(next) = next else { return false };
            let quoted = before.is_some_and(|q| matches!(q, '\'' | '"' | '`') && next.starts_with(q));
            if quoted
                && fits("")
                && let Some(tail) = s.strip_prefix(next.as_str())
            {
                let mark = out.len();
                out.push((name.as_str(), ""));
                if legacy_match_pieces(after, tail, counted, out, next.chars().last()) {
                    return true;
                }
                out.truncate(mark);
            }
            // Every other place the next literal occurs, nearest first.
            let mut from = s.chars().next().map_or(1, char::len_utf8);
            while let Some(at) = s.get(from..).and_then(|tail| tail.find(next.as_str())).map(|i| i + from) {
                let (Some(value), Some(tail)) = (s.get(..at), s.get(at + next.len()..)) else { return false };
                if !fits(value) {
                    from = at + next.chars().next().map_or(1, char::len_utf8);
                    continue;
                }
                let mark = out.len();
                out.push((name.as_str(), value));
                if legacy_match_pieces(after, tail, counted, out, next.chars().last()) {
                    return true;
                }
                out.truncate(mark);
                from = at + next.chars().next().map_or(1, char::len_utf8);
            }
            false
        }
    }
}

#[cfg(test)]
mod search_tests {
    use super::{SearchStats, Template, legacy_match_pieces, search};

    #[test]
    fn failed_search_visits_each_unbound_position_once() {
        let template = Template::parse("a{x}a{y}a{z}a{w}a{v}a{u}a{t}a{s}aZ{n}", Vec::new(), true).unwrap();
        let input = format!("{}Zx", "a".repeat(80));
        let mut stats = SearchStats::default();
        assert!(!search(&template.pieces, &input, true, &mut Vec::new(), None, &mut stats));
        assert!(stats.states > 80, "the search must exercise memoization");
        assert!(stats.states < 1000, "{stats:?}", stats = (stats.states, stats.transitions));
        assert!(stats.transitions < 50_000, "{stats:?}", stats = (stats.states, stats.transitions));
    }

    #[test]
    fn repeated_final_hole_requires_its_last_character_earlier() {
        let template = Template::parse("a{x}a{y}a{z}a{x}a{y}a{z}", Vec::new(), false).unwrap();
        let input = format!("{}b", "a".repeat(24));
        let mut stats = SearchStats::default();
        assert!(!search(&template.pieces, &input, false, &mut Vec::new(), None, &mut stats));
        assert_eq!(stats.states, 0);
    }

    #[test]
    fn repeated_holes_reject_impossible_character_counts() {
        let template = Template::parse("a{x}a{y}a{z}a{x}a{y}a{z}", Vec::new(), false).unwrap();
        let input = format!("{}ba", "a".repeat(80));
        let mut stats = SearchStats::default();
        assert!(!search(&template.pieces, &input, false, &mut Vec::new(), None, &mut stats));
        assert_eq!(stats.states, 0);
    }

    #[test]
    fn search_agrees_with_recursive_matcher_on_short_inputs() {
        let atoms = ["a", "é", "'", "`", "1"];
        let mut inputs = vec![String::new()];
        let mut level = vec![String::new()];
        for _ in 0..5 {
            level = level.iter().flat_map(|prefix| atoms.iter().map(move |atom| format!("{prefix}{atom}"))).collect();
            inputs.extend(level.iter().cloned());
        }
        inputs.extend(
            ["''a", "'é'aé", "`é`a`é`", "aéaé", "a1a1", "18446744073709551615a18446744073709551615", "18446744073709551616a18446744073709551616"]
                .map(str::to_string),
        );
        let sources = ["a{x}a{y}a", "{x}a{y}a{x}", "'{x}'a{y}", "`{x}`a`{x}`", "é{x}é{y}", "{n}a{n}", "a{n}a{x}", "a{x}", "{x}a", "a{x}a{y}a{x}a{y}"];
        for source in sources {
            for counted in [false, true] {
                let template = Template::parse(source, Vec::new(), counted).unwrap();
                for input in &inputs {
                    let mut expected = Vec::new();
                    let matched = legacy_match_pieces(&template.pieces, input, counted, &mut expected, None);
                    let mut actual = Vec::new();
                    let found = search(&template.pieces, input, counted, &mut actual, None, &mut SearchStats::default());
                    assert_eq!(found, matched, "{source:?}, {input:?}, counted={counted}");
                    if matched {
                        assert_eq!(actual, expected, "{source:?}, {input:?}, counted={counted}");
                    }
                }
            }
        }
    }
}
