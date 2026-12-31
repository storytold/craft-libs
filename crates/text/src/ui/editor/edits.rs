//! The editing rules of [`TextEditor`](super::TextEditor): one pass of inputs applied to the host's text, the
//! selection and the marked text. Offsets are chars of the host's text.

use std::hash::{Hash, Hasher};
use std::ops::Range;

use craft_behavior::kurbo::Point;
use craft_behavior::{Granularity, MoveMods, NavMove, SurroundingUnit};

use craft_ui::runtime::commands::ClipItem;

use super::{CaretAffinity, CaretStop, ClickRuns, EditKind, TextEditorCommand, TextEditorHost, TextSelection, hit_affinity};
use crate::quotes::{QuoteStyle, smart_quotes};

/// What the editor keeps between passes of one editing session.
#[derive(Clone, Debug, Default)]
pub(super) struct Session {
    /// The marked text's chars in the host's text while composing.
    pub preedit: Option<Range<usize>>,
    /// The converted segment within the marked text, in chars from its start.
    pub preedit_active: Option<Range<usize>>,
    /// The marked text as the editor last wrote it.
    pub preedit_text: String,
    /// A drag is extending the selection by the unit the press selected (the click run's count).
    pub dragging: Option<u32>,
    /// The chars the press selected, which a drag by word, line or paragraph keeps selected.
    pub drag_origin: Range<usize>,
    /// The word a double press selected: the Shift-clicks after it extend from the whole word, in either direction,
    /// while the selection holds it. A key move, Select All or a plain press ends it.
    pub word: Option<Range<usize>>,
    /// The pass time of the last edit, move or press: the caret blink restarts from it.
    pub blink_start: f64,
    /// Length and hash of the host's text as the last pass left it.
    pub seen: Option<(usize, u64)>,
    /// The selection the last pass left, to tell the app's own selection changes.
    pub last_selection: Option<TextSelection>,
    /// Whether the editor held the focus at the last pass, to tell a pass that gains it.
    pub focused: bool,
}

/// What a pass of inputs did.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Done {
    pub changed: bool,
    pub commit: bool,
    pub cancel: bool,
    pub next: bool,
    pub previous: bool,
}

/// Length and hash of `text`, to tell whether it changed between passes.
pub(super) fn fingerprint(text: &str) -> (usize, u64) {
    let mut hasher = std::hash::DefaultHasher::new();
    text.hash(&mut hasher);
    (text.len(), hasher.finish())
}

/// The chars of `text` in `range`.
pub(super) fn char_slice(text: &str, range: &Range<usize>) -> String {
    text.chars().skip(range.start).take(range.len()).collect()
}

/// The chars of the paragraph holding char `c`, without its line break.
fn paragraph_of(chars: &[char], c: usize) -> Range<usize> {
    let is_break = |ch: &char| matches!(ch, '\n' | '\r');
    let start = chars[..c].iter().rposition(is_break).map_or(0, |i| i + 1);
    let end = chars[c..].iter().position(is_break).map_or(chars.len(), |i| c + i);
    start..end
}

/// The selection a run of `count` quick clicks makes at char `at`: 1 a caret, 2 the word (letters and digits)
/// around it, 3 the laid-out line `line`, 4 the paragraph up to its line break, 5 all of `text`. Offsets past the
/// text are clamped.
pub fn click_selection(text: &str, at: usize, line: Option<Range<usize>>, count: u32) -> Range<usize> {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let c = at.min(n);
    match count {
        2 => {
            let word = |i: usize| chars.get(i).is_some_and(|ch| ch.is_alphanumeric());
            let (mut a, mut b) = (c, c);
            while a > 0 && word(a - 1) {
                a -= 1;
            }
            while word(b) {
                b += 1;
            }
            a..b
        }
        3 => line.map_or_else(|| paragraph_of(&chars, c), |l| l.start.min(n)..l.end.min(n)),
        4 => paragraph_of(&chars, c),
        5 => 0..n,
        _ => c..c,
    }
}

/// The selection unit of the `clicks`-th press, cycling through `runs` and restarting at the caret.
pub fn click_count(clicks: u32, runs: ClickRuns) -> u32 {
    let units: &[u32] = match runs {
        ClickRuns::Lines => &[1, 2, 3, 4, 5],
        ClickRuns::Paragraphs => &[1, 2, 4, 5],
    };
    units[((clicks.max(1) - 1) % units.len() as u32) as usize]
}

/// The next word edge from char `from`: forward skips non-word chars then word chars (letters and digits), backward
/// the same leftward in logical order.
pub fn word_boundary(text: &str, from: usize, forward: bool) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let mut i = from.min(chars.len());
    if forward {
        while i < chars.len() && !chars[i].is_alphanumeric() {
            i += 1;
        }
        while i < chars.len() && chars[i].is_alphanumeric() {
            i += 1;
        }
    } else {
        while i > 0 && !chars[i - 1].is_alphanumeric() {
            i -= 1;
        }
        while i > 0 && chars[i - 1].is_alphanumeric() {
            i -= 1;
        }
    }
    i
}

/// The move a key means in text that runs vertically: Up is the previous char, Down the next, Back the next column
/// and Forward the previous one (right-to-left columns). Other moves and horizontal text unchanged.
pub(super) fn flow_move(step: NavMove, vertical: bool) -> NavMove {
    if !vertical {
        return step;
    }
    match step {
        NavMove::Up => NavMove::Back,
        NavMove::Down => NavMove::Forward,
        NavMove::Back => NavMove::Down,
        NavMove::Forward => NavMove::Up,
        other => other,
    }
}

/// One pass of edits over the host's text.
pub(super) struct Edits<'a> {
    pub host: &'a mut dyn TextEditorHost,
    pub session: &'a mut Session,
    pub selection: TextSelection,
    pub smart_quotes: Option<QuoteStyle>,
    pub esc_commits: bool,
    pub done: Done,
}

impl Edits<'_> {
    fn chars(&self) -> usize {
        self.host.text().chars().count()
    }

    /// The selection as a range within the text.
    pub fn clamped(&self) -> Range<usize> {
        let chars = self.chars();
        let range = self.selection.range();
        range.start.min(chars)..range.end.min(chars)
    }

    fn clamp_selection(&mut self) {
        let chars = self.chars();
        self.selection.caret = self.selection.caret.min(chars);
        self.selection.anchor = self.selection.anchor.min(chars);
    }

    /// Ends the composition in the editor's state, keeping the marked text as typed.
    pub fn end_composition(&mut self) {
        if self.session.preedit.is_some() {
            self.host.settle_composition();
        }
        self.session.preedit = None;
        self.session.preedit_active = None;
        self.session.preedit_text.clear();
    }

    /// Whether the marked range still holds the text the composition wrote.
    fn preedit_is_current(&self) -> bool {
        let text = self.host.text();
        self.session.preedit.as_ref().is_some_and(|r| r.end <= text.chars().count() && char_slice(text, r) == self.session.preedit_text)
    }

    /// Observes host composition on every pass without reinserting it. External text edits clamp the selection and
    /// drop a marked range that no longer holds the composition's text.
    pub fn reconcile(&mut self) {
        if let Some(composition) = self.host.composition() {
            if let Some(marked) = composition.marked_text(self.host.text()) {
                self.session.preedit_text = marked.to_owned();
                self.session.preedit_active = composition.active.filter(|active| active.start <= active.end && active.end <= composition.range.len());
                self.session.preedit = Some(composition.range);
            } else {
                self.end_composition();
            }
        } else if self.session.seen.is_some_and(|seen| seen != fingerprint(self.host.text())) && !self.preedit_is_current() {
            self.end_composition();
        }
        self.clamp_selection();
    }

    /// The host owns both the actual inserted range and the post-edit selection, including autocorrection.
    fn replace(&mut self, range: Range<usize>, text: &str, kind: EditKind) -> Option<Range<usize>> {
        let replacement = self.host.replace(range, text, kind)?;
        self.selection = replacement.selection;
        Some(replacement.range)
    }

    /// Replace the selection with `text` (line endings become `\n`). An application edit ends a live composition.
    pub fn insert_text(&mut self, text: &str, kind: EditKind) -> bool {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let range = self.clamped();
        if range.is_empty() && text.is_empty() {
            return false;
        }
        if self.replace(range, &text, kind).is_none() {
            return false;
        }
        self.end_composition();
        true
    }

    /// Typed text: straight quotes follow the style, when there is one.
    pub fn insert_typed(&mut self, text: &str) -> bool {
        let Some(style) = self.smart_quotes else {
            return self.insert_text(text, EditKind::Typed);
        };
        let start = self.selection.range().start;
        let before = start.checked_sub(1).and_then(|i| self.host.text().chars().nth(i));
        let text = smart_quotes(text, before, style);
        self.insert_text(&text, EditKind::Typed)
    }

    /// The selected chars, for the clipboard; `None` with an empty selection.
    pub fn selected_text(&self) -> Option<String> {
        let range = self.clamped();
        (!range.is_empty()).then(|| char_slice(self.host.text(), &range))
    }

    /// What Copy and Cut put on the clipboard: the selected chars, with the host's HTML of them beside;
    /// `None` with an empty selection.
    pub fn copied(&mut self) -> Option<Vec<ClipItem>> {
        let text = self.selected_text()?;
        let html = self.host.copy_html(self.selection);
        Some(html.into_iter().map(|html| ClipItem::Html(html.into())).chain([ClipItem::Text(text.into())]).collect())
    }

    /// Lets the host take Tab or Shift+Tab ([`TextEditorHost::tab_keys`]); `false` when it doesn't.
    pub fn host_tab(&mut self, back: bool) -> bool {
        self.clamp_selection();
        let selection = self.selection;
        let Some(changed) = self.host_edit(|host| host.tab_keys()?.tab(selection, back)) else { return false };
        self.done.changed |= changed;
        true
    }

    /// Lets the host take Alt+Backspace or Alt+Delete ([`TextEditorHost::alt_delete_keys`]).
    pub fn host_alt_delete(&mut self, forward: bool) {
        self.clamp_selection();
        let selection = self.selection;
        let changed = self.host_edit(|host| host.alt_delete_keys()?.alt_delete(selection, forward));
        self.done.changed |= changed.unwrap_or(false);
    }

    /// Runs an edit the host made itself and adopts the selection it left; whether the text changed, or `None` when
    /// the host made none. An edit ends a live composition first, so the host never edits around marked text.
    fn host_edit(&mut self, edit: impl FnOnce(&mut dyn TextEditorHost) -> Option<TextSelection>) -> Option<bool> {
        let before = fingerprint(self.host.text());
        self.end_composition();
        let selection = edit(&mut *self.host)?;
        self.session.word = None;
        self.selection = selection;
        self.clamp_selection();
        Some(fingerprint(self.host.text()) != before)
    }

    /// Delete the selection ([`EditKind::Deleted`]); the caller has copied it.
    pub fn delete_selection(&mut self) -> bool {
        let range = self.clamped();
        if range.is_empty() || self.replace(range, "", EditKind::Deleted).is_none() {
            return false;
        }
        self.end_composition();
        true
    }

    /// New marked text (or its end, with empty `text`). Returns the range of marked text that ended, for a commit
    /// to replace.
    pub fn preedit(&mut self, text: &str, active: Option<Range<usize>>) -> Option<Range<usize>> {
        let chars = self.chars();
        let marked = self.session.preedit.clone().filter(|r| r.end <= chars);
        let active = active.filter(|a| a.end <= text.chars().count());
        if text.is_empty() {
            return marked;
        }
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let range = marked.unwrap_or_else(|| self.clamped());
        if let Some(written) = self.replace(range, &text, EditKind::Composing) {
            // The marked text is what the host kept of it.
            self.session.preedit_text = char_slice(self.host.text(), &written);
            self.session.preedit_active = active.filter(|a| a.end <= written.len());
            self.session.preedit = Some(written);
            self.done.changed = true;
        }
        None
    }

    /// The text a composition committed, replacing its `marked` range.
    pub fn commit_marked(&mut self, marked: Range<usize>, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if self.replace(marked, &text, EditKind::Committed).is_some() {
            self.session.preedit = None;
            self.session.preedit_active = None;
            self.session.preedit_text.clear();
            self.done.changed = true;
        }
    }

    /// The marked text that ended without a commit is deleted.
    pub fn drop_marked(&mut self, marked: Range<usize>) {
        if self.replace(marked, "", EditKind::Composing).is_some() {
            self.session.preedit = None;
            self.session.preedit_active = None;
            self.session.preedit_text.clear();
            self.done.changed = true;
        }
    }

    /// An input method's delete-surrounding: the text around the marked text, or the selection, counted in `unit`.
    pub fn delete_around(&mut self, before: usize, after: usize, unit: SurroundingUnit) -> bool {
        let chars = self.chars();
        let range = self.session.preedit.clone().filter(|r| r.end <= chars).unwrap_or_else(|| self.clamped());
        let (start, end) = (range.start, range.end);
        let (before, after) = {
            let text = self.host.text();
            let byte = |at: usize| text.char_indices().nth(at).map_or(text.len(), |(byte, _)| byte);
            (unit.chars_before(before, &text[..byte(start)]), unit.chars_after(after, &text[byte(end)..]))
        };
        let to = end.saturating_add(after).min(chars);
        let from = start.saturating_sub(before);
        if from >= start && end >= to {
            return false;
        }
        // The trailing run first, so the leading run's offsets stay valid.
        if end < to && self.replace(end..to, "", EditKind::Deleted).is_none() {
            return false;
        }
        if from < start && self.replace(from..start, "", EditKind::Deleted).is_none() {
            return false;
        }
        // Replacement selections belong to the host; only editor-owned marked offsets need this adjustment.
        let shift = start - from;
        if let Some(r) = self.session.preedit.as_mut() {
            *r = r.start.saturating_sub(shift)..r.end.saturating_sub(shift);
        }
        true
    }

    /// Move the caret to `to` (clamped), extending the selection with `extend`.
    fn move_caret(&mut self, to: usize, extend: bool) {
        self.selection.caret = to.min(self.chars());
        if !extend {
            self.selection.anchor = self.selection.caret;
        }
    }

    /// Runs one of the session's commands. Commit and Cancel wait while a composition is open: the key belongs to the
    /// input method then. The Character panel toggle sets `character_panel`.
    pub fn command(&mut self, command: TextEditorCommand, character_panel: &mut bool) {
        match command.along_flow(self.host.vertical()) {
            TextEditorCommand::Commit => self.done.commit |= self.session.preedit.is_none(),
            TextEditorCommand::Cancel => self.done.cancel |= self.session.preedit.is_none(),
            TextEditorCommand::CharacterPanel => *character_panel = true,
            command => {
                if let Some(key) = command.style_key(self.selection.is_empty()) {
                    let handled = self.host.style_key(key, self.selection);
                    if !handled && let Some((step, mods)) = command.fallback() {
                        self.move_along(step, mods);
                    }
                }
            }
        }
    }

    /// The caret move an arrow key means, in the flow of the text: in vertical text Up is the previous char.
    pub fn motion(&mut self, step: NavMove, mods: MoveMods) {
        if matches!(step, NavMove::PageUp | NavMove::PageDown) && mods == MoveMods::PLAIN && !self.host.plain_page_keys_move_caret() {
            return;
        }
        let step = flow_move(step, self.host.vertical());
        self.move_along(step, mods);
    }

    /// A move of the caret along the text, whatever its flow: Back and Forward by char or word, Up and Down by line.
    pub fn move_along(&mut self, step: NavMove, mods: MoveMods) {
        self.clamp_selection();
        let text = self.host.text().to_owned();
        let chars = text.chars().count();
        let caret = self.selection.caret;
        let range = self.selection.range();
        let mut affinity = CaretAffinity::Downstream;
        let to = match step {
            NavMove::Back | NavMove::Forward => {
                let forward = step == NavMove::Forward;
                if mods.by != Granularity::Unit {
                    self.host.caret_stop(caret, CaretStop::Word, forward).unwrap_or_else(|| word_boundary(&text, caret, forward))
                } else if !range.is_empty() && !mods.extend {
                    if forward { range.end } else { range.start }
                } else if forward {
                    caret + 1
                } else {
                    caret.saturating_sub(1)
                }
            }
            NavMove::Up | NavMove::Down => {
                let up = step == NavMove::Up;
                // Ctrl+Up and Ctrl+Down off the Mac: the arrow's lead with no unit of its own.
                let by_paragraph = mods.lead && mods.by == Granularity::Unit;
                if matches!(mods.by, Granularity::Paragraph | Granularity::Document) {
                    if up { 0 } else { chars }
                } else if let Some(offset) = by_paragraph.then(|| self.host.paragraph_caret_stop(caret, !up, mods.extend)).flatten() {
                    offset
                } else {
                    let (offset, side) = self.host.line_step(caret, self.selection.affinity, if up { -1 } else { 1 });
                    affinity = side;
                    offset
                }
            }
            NavMove::Start | NavMove::End => {
                let end = step == NavMove::End;
                if mods.by == Granularity::Document {
                    if end { chars } else { 0 }
                } else {
                    let (offset, side) = self.host.line_edge(caret, self.selection.affinity, end);
                    affinity = side;
                    offset
                }
            }
            NavMove::PageUp => 0,
            NavMove::PageDown => chars,
            _ => {
                affinity = self.selection.affinity;
                caret
            }
        };
        self.session.word = None;
        self.end_composition();
        self.move_caret(to, mods.extend);
        self.selection.affinity = affinity;
    }

    /// Backspace or Delete.
    pub fn delete(&mut self, forward: bool, by: Granularity) -> bool {
        self.clamp_selection();
        let selection = self.selection;
        if by == Granularity::Word
            && let Some(changed) = self.host_edit(|host| host.delete_word(selection, forward))
        {
            return changed;
        }
        let text = self.host.text().to_owned();
        let chars = text.chars().count();
        let range = self.clamped();
        let range = if range.is_empty() {
            let at = range.start;
            let to = match (forward, by) {
                (false, Granularity::Line | Granularity::Paragraph | Granularity::Document) => {
                    self.host.line_edge(at, self.selection.affinity, false).0
                }
                (false, Granularity::Word) => word_boundary(&text, at, false),
                (false, _) => at.saturating_sub(1),
                (true, Granularity::Unit) => (at + 1).min(chars),
                (true, _) => word_boundary(&text, at, true),
            };
            to.min(at)..to.max(at)
        } else {
            range
        };
        if range.is_empty() {
            return false;
        }
        if self.replace(range, "", EditKind::Deleted).is_none() {
            return false;
        }
        self.end_composition();
        true
    }

    /// Select everything.
    pub fn select_all(&mut self) {
        self.session.word = None;
        self.end_composition();
        self.selection = TextSelection::new(0, self.chars());
    }

    /// A primary press at `at` (document units), the `clicks`-th of its run, at pass time `time`: places the caret
    /// (Shift extends), selects by the click run's count and starts a drag.
    pub fn press(&mut self, at: Point, shift: bool, clicks: u32, runs: ClickRuns, time: f64) {
        self.end_composition();
        let (offset, line) = self.host.hit(at);
        let chars = self.chars();
        let offset = offset.min(chars);
        let count = click_count(clicks, runs);
        let affinity = hit_affinity(&self.host.lines(), offset, line);
        let selected = self.selection.range();
        // A Shift-click after a double press extends from the whole word: the far end of the word stays, whichever
        // side the click is on, and a click inside the word keeps just the word.
        let word = self.session.word.take().filter(|word| shift && count == 1 && selected.start <= word.start && word.end <= selected.end);
        self.session.drag_origin = offset..offset;
        if let Some(word) = word {
            self.selection = if offset < word.start {
                TextSelection::new(word.end, offset).with_affinity(affinity)
            } else if offset > word.end {
                TextSelection::new(word.start, offset).with_affinity(affinity)
            } else {
                TextSelection::new(word.start, word.end)
            };
            self.session.word = Some(word);
        } else {
            self.selection.caret = offset;
            self.selection.affinity = affinity;
            if !shift {
                self.selection.anchor = offset;
            }
        }
        if count >= 2 {
            let line_range = (count == 3).then(|| self.host.line_range(line));
            let range = click_selection(self.host.text(), offset, line_range, count);
            let side = if count == 3 || range.end == offset { hit_affinity(&self.host.lines(), range.end, line) } else { CaretAffinity::Downstream };
            self.selection = TextSelection::new(range.start, range.end).with_affinity(side);
            self.session.word = (count == 2 && !range.is_empty()).then(|| range.clone());
            self.session.drag_origin = range;
        }
        self.session.dragging = Some(count);
        self.session.blink_start = time;
    }

    /// The pointer moved with the button held after a press: extend the selection by the press's unit.
    pub fn drag(&mut self, at: Point) {
        let Some(count) = self.session.dragging else { return };
        let (offset, line) = self.host.hit(at);
        let offset = offset.min(self.chars());
        if count <= 1 {
            self.selection.caret = offset;
            self.selection.affinity = hit_affinity(&self.host.lines(), offset, line);
            return;
        }
        let line_range = (count == 3).then(|| self.host.line_range(line));
        let range = click_selection(self.host.text(), offset, line_range, count);
        let origin = self.session.drag_origin.clone();
        self.selection = if range.start < origin.start {
            TextSelection::new(origin.end, range.start)
        } else {
            let caret = range.end.max(origin.end);
            let side = if count == 3 || caret == offset { hit_affinity(&self.host.lines(), caret, line) } else { CaretAffinity::Downstream };
            TextSelection::new(origin.start, caret).with_affinity(side)
        };
    }
}
