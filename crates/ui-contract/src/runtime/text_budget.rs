//! What of an inserted text enters a field, shared by the text pipeline and the egui text-buffer adapter.

use std::borrow::Cow;

/// The insertion prefix that fits after replacing `selection` (character indices), keeping supplementary characters whole.
/// `None` when nothing of `insert` fits: the text and its selection then stay as they are.
pub(crate) fn utf16_insert<'a>(text: &str, selection: std::ops::Range<usize>, insert: &'a str, limit: Option<usize>) -> Option<&'a str> {
    let Some(limit) = limit else { return Some(insert) };
    let used = text.chars().enumerate().filter(|(at, _)| !selection.contains(at)).map(|(_, c)| c.len_utf16()).fold(0usize, usize::saturating_add);
    let mut room = limit.saturating_sub(used);
    let mut end = 0;
    for (at, c) in insert.char_indices() {
        if c.len_utf16() > room {
            break;
        }
        room -= c.len_utf16();
        end = at + c.len_utf8();
    }
    insert.get(..end).filter(|accepted| insert.is_empty() || !accepted.is_empty())
}

/// The characters that end a line: the ASCII breaks with vertical tab and form feed, and the Unicode next line, line
/// separator and paragraph separator.
const LINE_ENDS: [char; 7] = ['\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'];

/// The first line of `text`; `text` with spaces for its line breaks when it starts with one.
pub(crate) fn first_line(text: &str) -> Cow<'_, str> {
    match text.find(LINE_ENDS) {
        None => Cow::Borrowed(text),
        Some(0) => Cow::Owned(text.replace(LINE_ENDS, " ")),
        Some(end) => Cow::Borrowed(&text[..end]),
    }
}
