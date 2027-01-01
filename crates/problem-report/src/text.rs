//! Finished text that remembers where a mask replaced something.

use std::ops::Range;

/// Text of a report, with the places where a mask stands for something that was taken out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReportText {
    text: String,
    masked: Vec<Range<usize>>,
}

/// A place in a text and what replaces it.
#[derive(Debug)]
pub(crate) struct Edit {
    pub(crate) range: Range<usize>,
    pub(crate) with: String,
}

impl Edit {
    pub(crate) fn new(range: Range<usize>, with: impl Into<String>) -> Self {
        Self { range, with: with.into() }
    }
}

/// Maps a replaced range to its place in the result.
struct Change {
    before: Range<usize>,
    after: Range<usize>,
}

impl ReportText {
    /// Text without any masked place.
    pub(crate) fn plain(text: impl Into<String>) -> Self {
        Self { text: text.into(), masked: Vec::new() }
    }

    /// The text.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The byte ranges of [`as_str`](Self::as_str) that a mask wrote, in order. A preview can mark them.
    pub fn masked(&self) -> &[Range<usize>] {
        &self.masked
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub(crate) fn push_str(&mut self, text: &str) {
        self.text.push_str(text);
    }

    pub(crate) fn push(&mut self, other: &ReportText) {
        let by = self.text.len();
        self.text.push_str(&other.text);
        self.masked.extend(other.masked.iter().map(|m| m.start + by..m.end + by));
    }

    /// The part of the text in `range`, whose ends are character boundaries.
    pub(crate) fn slice(&self, range: Range<usize>) -> ReportText {
        let first = self.masked.partition_point(|m| m.end <= range.start);
        let masked = self
            .masked
            .iter()
            .skip(first)
            .take_while(|m| m.start < range.end)
            .map(|m| m.start.max(range.start) - range.start..m.end.min(range.end) - range.start)
            .collect();
        ReportText { text: self.text.get(range).unwrap_or_default().to_owned(), masked }
    }

    /// The first `chars` characters.
    pub(crate) fn first_chars(&self, chars: usize) -> ReportText {
        let end = self.text.char_indices().nth(chars).map_or(self.text.len(), |(at, _)| at);
        self.slice(0..end)
    }

    /// Where to cut a text of more than `most` characters so that an ellipsis has room after it. A mask is not divided.
    pub(crate) fn cut_for(&self, most: usize) -> Option<usize> {
        self.text.char_indices().nth(most)?;
        let (end, _) = self.text.char_indices().nth(most.saturating_sub(1))?;
        Some(self.mask_around(end).map_or(end, |mask| mask.start))
    }

    /// The lines without their line breaks.
    pub(crate) fn lines(&self) -> impl Iterator<Item = ReportText> {
        let mut at = 0;
        self.text.split_inclusive('\n').map(move |line| {
            let start = at;
            at += line.len();
            self.slice(start..start + line.strip_suffix('\n').unwrap_or(line).len())
        })
    }

    /// The lines, without the spaces at their ends, with `between` in the place of the line breaks.
    pub(crate) fn joined(&self, between: &str) -> ReportText {
        let mut out = ReportText::default();
        for (i, line) in self.lines().enumerate() {
            if i > 0 {
                out.push_str(between);
            }
            let end = line.text.trim_end().len();
            out.push(&line.slice(0..end));
        }
        out
    }

    /// Whether `at` is inside a masked place.
    pub(crate) fn mask_around(&self, at: usize) -> Option<&Range<usize>> {
        let mask = self.masked.get(self.masked.partition_point(|m| m.end <= at))?;
        mask.contains(&at).then_some(mask)
    }

    /// The text with `edits` made and their places marked. The edits are in order and do not overlap. One that touches a part
    /// of an earlier mask replaces the whole mask.
    pub(crate) fn edited(self, edits: Vec<Edit>) -> ReportText {
        self.edited_tracking(edits, &mut Vec::new())
    }

    /// Applies edits and moves the selected ranges into the result.
    pub(crate) fn edited_tracking(self, edits: Vec<Edit>, selected: &mut Vec<Range<usize>>) -> ReportText {
        if edits.is_empty() {
            return self;
        }
        let mut out = ReportText { text: String::with_capacity(self.text.len()), masked: Vec::with_capacity(self.masked.len() + edits.len()) };
        let mut changes: Vec<Change> = Vec::new();
        let mut done = 0;
        for edit in edits {
            let start = self.mask_around(edit.range.start).map_or(edit.range.start, |m| m.start);
            let last = edit.range.end.saturating_sub(1).max(edit.range.start);
            let end = self.mask_around(last).map_or(edit.range.end, |m| m.end).max(edit.range.end);
            if start < done {
                // Two edits touch the same earlier mask: the first one has replaced it.
                done = done.max(end);
                if let Some(change) = changes.last_mut() {
                    change.before.end = done;
                }
                continue;
            }
            out.push(&self.slice(done..start));
            let at = out.text.len();
            out.text.push_str(&edit.with);
            if !edit.with.is_empty() {
                out.masked.push(at..out.text.len());
            }
            if !selected.is_empty() {
                changes.push(Change { before: start..end, after: at..out.text.len() });
            }
            done = end;
        }
        out.push(&self.slice(done..self.text.len()));
        for range in selected.iter_mut() {
            *range = moved_boundary(&changes, range.start, false)..moved_boundary(&changes, range.end, true);
        }
        selected.retain(|range| !range.is_empty());
        out
    }
}

fn moved_boundary(changes: &[Change], at: usize, end: bool) -> usize {
    let next = changes.partition_point(|change| change.before.end <= at);
    if let Some(change) = changes.get(next).filter(|change| change.before.start < at) {
        return if end { change.after.end } else { change.after.start };
    }
    next.checked_sub(1).and_then(|previous| changes.get(previous)).map_or(at, |change| change.after.end + (at - change.before.end))
}

impl std::fmt::Display for ReportText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}
