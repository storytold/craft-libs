//! Pure insertion budgets shared by the text pipeline and the egui text-buffer adapter.

/// The text to put in place of `selection` (character indices): the prefix of `insert` that fits, keeping supplementary
/// characters whole. When the text around the selection fills the limit by itself, the selected text stays as it is
/// instead of being lost for nothing.
pub(crate) fn utf16_insert<'a>(text: &'a str, selection: std::ops::Range<usize>, insert: &'a str, limit: Option<usize>) -> &'a str {
    let Some(limit) = limit else { return insert };
    let used = text.chars().enumerate().filter(|(at, _)| !selection.contains(at)).map(|(_, c)| c.len_utf16()).fold(0usize, usize::saturating_add);
    let mut room = limit.saturating_sub(used);
    if room == 0 && !insert.is_empty() {
        let byte = |at: usize| text.char_indices().nth(at).map_or(text.len(), |(byte, _)| byte);
        return text.get(byte(selection.start)..byte(selection.end)).unwrap_or_default();
    }
    let mut end = 0;
    for (at, c) in insert.char_indices() {
        if c.len_utf16() > room {
            break;
        }
        room -= c.len_utf16();
        end = at + c.len_utf8();
    }
    insert.get(..end).unwrap_or_default()
}
