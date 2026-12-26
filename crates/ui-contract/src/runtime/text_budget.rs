//! Pure insertion budgets shared by the text pipeline and the egui text-buffer adapter.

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
