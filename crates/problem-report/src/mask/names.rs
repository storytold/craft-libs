//! Names that the app or the system knows: the user, the computer, open documents, layers, presets, printers.

use std::collections::HashMap;

use unicode_normalization::UnicodeNormalization as _;

use super::scan::{char_at, char_before, fold, joins, next, part, rest, run};
use super::{Masks, mark_end};
use crate::text::{Edit, ReportText};

#[derive(Clone, Debug)]
struct Name {
    folded: Vec<char>,
    with: String,
}

/// Names by their first character, the longest first.
#[derive(Clone, Debug, Default)]
pub(super) struct Names {
    by_first: HashMap<char, Vec<Name>>,
}

impl Names {
    /// Adds a name that becomes `with`, in each form in which a system or a message can write it.
    pub(super) fn add(&mut self, name: &str, with: &str) {
        let name = name.trim();
        self.add_form(name.chars(), with);
        self.add_form(name.nfc(), with);
        self.add_form(name.nfd(), with);
        if name.contains(['"', '\\']) {
            self.add_form(name.escape_debug(), with);
        }
    }

    fn add_form(&mut self, form: impl Iterator<Item = char>, with: &str) {
        let folded: Vec<char> = form.map(fold).collect();
        // One letter or a short number is in every text: taking it out would leave nothing to read.
        let short = match folded.as_slice() {
            [] => true,
            [one] => one.is_ascii(),
            [..] => folded.len() < 4 && folded.iter().all(|c| !c.is_alphabetic() && c.is_ascii()),
        };
        let Some(first) = folded.first().copied().filter(|_| !short) else { return };
        let list = self.by_first.entry(first).or_default();
        if list.iter().any(|n| n.folded == folded) {
            return;
        }
        let at = list.partition_point(|n| n.folded.len() >= folded.len());
        list.insert(at, Name { folded, with: with.to_owned() });
    }

    /// Every whole word or phrase of `text` that is one of the names.
    pub(super) fn find(&self, masks: &Masks, text: &ReportText) -> Vec<Edit> {
        let mut edits = Vec::new();
        let t = text.as_str();
        let mut at = 0;
        while let Some(c) = char_at(t, at) {
            // A layer called `file` is not the word in `<file>`.
            if let Some(end) = text.mask_around(at).map(|m| m.end).or_else(|| mark_end(t, at)) {
                at = end;
                continue;
            }
            if let Some(end) = extension_at(masks, t, at) {
                at = end;
                continue;
            }
            let found = self.by_first.get(&fold(c)).and_then(|names| names.iter().find_map(|name| Some((name.ends_at(t, at)?, name))));
            if let Some((end, name)) = found {
                edits.push(Edit::new(at..end, name.with.clone()));
                at = end;
            } else {
                at = next(t, at);
            }
        }
        edits
    }
}

fn extension_at(masks: &Masks, text: &str, at: usize) -> Option<usize> {
    let dot = at.checked_sub(1)?;
    if char_at(text, dot) != Some('.')
        || !char_before(text, dot).is_some_and(|c| !c.is_whitespace() && !matches!(c, '/' | '\\' | '.' | '=' | ':' | '"' | '\'' | '`'))
    {
        return None;
    }
    let end = run(text, at, |c| c.is_ascii_alphanumeric());
    (end > at && !char_at(text, end).is_some_and(char::is_alphanumeric) && masks.is_extension(part(text, at, end))).then_some(end)
}

impl Name {
    fn ends_at(&self, text: &str, at: usize) -> Option<usize> {
        if joins(char_before(text, at), self.folded.first().copied()) {
            return None;
        }
        let end = literal_end(text, at, &self.folded)?;
        (!joins(self.folded.last().copied(), char_at(text, end))).then_some(end)
    }
}

/// Where `folded` ends in `text` when it starts at `at`, in any case.
pub(super) fn literal_end(text: &str, at: usize, folded: &[char]) -> Option<usize> {
    let mut chars = rest(text, at).char_indices();
    for want in folded {
        let (_, c) = chars.next()?;
        if fold(c) != *want {
            return None;
        }
    }
    Some(chars.next().map_or(text.len(), |(i, _)| at + i))
}
