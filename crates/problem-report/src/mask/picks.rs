//! What the person picked in the finished text to hide it, also when a limit had cut the text there.

use std::collections::HashMap;

use super::names::literal_end;
use super::scan::{fold, part, rest};
use super::{Masks, hidden_edits, is_mark};
use crate::text::ReportText;

/// What stands for the rest of a text that a limit cut.
const CUT: &str = "\u{2026}";
/// Fewer characters than this before a cut are in every text. They are hidden only where the text goes on as it did there.
const CLEAR_CHARS: usize = 4;
/// Characters after the cut that tell where a text goes on in the same way.
const FOLLOWING_CHARS: usize = 16;

/// One line to hide.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pick {
    text: Vec<char>,
    /// What has to stand after it. Empty for a pick that is hidden everywhere.
    follows: Vec<char>,
}

impl Pick {
    pub(super) fn new(line: &str) -> Self {
        Self { text: line.chars().map(fold).collect(), follows: Vec::new() }
    }

    /// The words of a pick before the ellipsis of a cut text. `after` is what the cut took away.
    fn before_cut(shown: &str, after: &str) -> Option<Self> {
        let text = shown.trim_end();
        if text.is_empty() || is_mark(text) {
            return None;
        }
        let mut pick = Self::new(text);
        if pick.text.len() < CLEAR_CHARS {
            pick.follows = rest(shown, text.len()).chars().chain(after.chars()).take(FOLLOWING_CHARS).map(fold).collect();
        }
        Some(pick)
    }

    /// Where the pick ends in `t` when it starts at `at`.
    pub(super) fn ends_at(&self, t: &str, at: usize) -> Option<usize> {
        let end = literal_end(t, at, &self.text)?;
        (self.follows.is_empty() || literal_end(t, end, &self.follows).is_some()).then_some(end)
    }
}

/// The texts of a report that have a limit. A pick that reaches the ellipsis of one hides the words before it in every other
/// text, and that one stays as the person saw it: cut again, it would show the words after them.
#[derive(Default)]
pub(crate) struct ShortTexts {
    place: usize,
    picked: HashMap<usize, ShortText>,
    picks: Vec<Pick>,
}

impl ShortTexts {
    /// The next text, in at most `most` characters.
    pub(crate) fn add(&mut self, masks: &Masks, source: ReportText, most: usize) -> ReportText {
        let place = self.place;
        self.place += 1;
        let source = self.picked.get(&place).cloned().unwrap_or(ShortText { text: source, after: None });
        let (short, picks) = masks.short(source, most);
        let text = short.text.clone();
        if !picks.is_empty() {
            self.picked.insert(place, short);
            self.picks.extend(picks);
        }
        text
    }
}

/// A text that can end in the ellipsis of a cut.
#[derive(Clone)]
struct ShortText {
    text: ReportText,
    /// The start of what the ellipsis stands for.
    after: Option<String>,
}

impl Masks {
    /// Makes texts that have a limit. The masks that it returns hide the words before each ellipsis that a pick reaches too.
    /// `make` adds the same texts in the same order each time.
    pub(crate) fn with_short_texts<T>(&self, make: impl Fn(&Masks, &mut ShortTexts) -> T) -> (Masks, T) {
        let mut masks = self.clone();
        let mut texts = ShortTexts::default();
        // The person picked each ellipsis in the text that the picks before it had made, and a later pick can change that text.
        for pick in std::mem::take(&mut masks.hidden) {
            let reaches_cut = pick.text.ends_with(&['\u{2026}']);
            masks.hidden.push(pick);
            if reaches_cut {
                masks.add_cut_picks(&mut texts, &make);
            }
        }
        let made = masks.add_cut_picks(&mut texts, &make);
        (masks, made)
    }

    /// Makes the texts again for as long as they give new picks.
    fn add_cut_picks<T>(&mut self, texts: &mut ShortTexts, make: &impl Fn(&Masks, &mut ShortTexts) -> T) -> T {
        loop {
            texts.place = 0;
            let made = make(self, texts);
            let known = self.hidden.len();
            for pick in std::mem::take(&mut texts.picks) {
                if !self.hidden.contains(&pick) {
                    self.hidden.push(pick);
                }
            }
            if self.hidden.len() == known {
                return made;
            }
        }
    }

    /// `source` in at most `most` characters, the last of them an ellipsis when it was longer, and the picks that reach the
    /// ellipsis.
    fn short(&self, source: ShortText, most: usize) -> (ShortText, Vec<Pick>) {
        let mut picks = Vec::new();
        let mut short = self.mask_cut(source, &mut picks);
        // `<hidden>` can be longer than what it stands for, so a cut text can need another cut.
        while let Some(end) = short.text.cut_for(most) {
            let gone = rest(short.text.as_str(), end);
            let earlier = short.after.as_deref().unwrap_or_default();
            let gone = if short.after.is_some() { gone.strip_suffix(CUT).unwrap_or(gone) } else { gone };
            let after = gone.chars().chain(earlier.chars()).take(FOLLOWING_CHARS).collect();
            let mut text = short.text.slice(0..end);
            text.push_str(CUT);
            short = self.mask_cut(ShortText { text, after: Some(after) }, &mut picks);
        }
        (short, picks)
    }

    /// [`mask_picks`](Self::mask_picks) for a text that can end in the ellipsis of a cut.
    fn mask_cut(&self, mut short: ShortText, picks: &mut Vec<Pick>) -> ShortText {
        loop {
            let t = short.text.as_str();
            let ranges = self.hidden(t);
            if ranges.is_empty() {
                return short;
            }
            let picked = ranges.iter().any(|range| range.end == t.len());
            if picked && let Some((after, shown)) = short.after.take().zip(t.strip_suffix(CUT)) {
                let at_cut = ranges.iter().filter(|range| range.end == t.len());
                picks.extend(at_cut.filter_map(|range| Pick::before_cut(part(t, range.start, shown.len()), &after)));
            }
            short.text = short.text.edited(hidden_edits(ranges));
        }
    }
}
