//! The in-cell editor of the grid: the draft, its modes and formula point mode.

use craft_behavior::{CellSpace, EditorInput, Granularity, MoveMods, NavMove, TextPos};
use std::collections::VecDeque;
use std::ops::Range;

use super::{CellAt, CellRange, absolute_range_reference};

/// The characters after which a formula expects a reference.
const OPERATORS: &str = "=+-*/(,^&<>:;";

/// How a cell is open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Mode {
    /// Not open.
    #[default]
    Ready,
    /// Typing replaced the content: the arrows move to another cell.
    Enter,
    /// F2 or a double click: the arrows move the caret.
    Edit,
}

/// Whether `input` belongs to a composition; the text of a commit follows its `ImeCommit`.
fn of_input_method(input: &EditorInput) -> bool {
    matches!(input, EditorInput::Preedit { .. } | EditorInput::DeleteSurrounding { .. } | EditorInput::EndComposition | EditorInput::ImeCommit)
}

/// A single-line draft with a caret, a selection anchor and the composition in progress.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Draft {
    text: String,
    caret: usize,
    anchor: Option<usize>,
    preedit: Option<String>,
}

fn previous(text: &str, at: usize) -> usize {
    text[..at].char_indices().next_back().map_or(0, |(i, _)| i)
}

fn next(text: &str, at: usize) -> usize {
    text[at..].chars().next().map_or(text.len(), |c| at + c.len_utf8())
}

fn word_start(text: &str, at: usize) -> usize {
    let head = &text[..at];
    let trimmed = head.trim_end().len();
    head[..trimmed].trim_end_matches(char::is_alphanumeric).len()
}

fn word_end(text: &str, at: usize) -> usize {
    let tail = &text[at..];
    let skipped = tail.len() - tail.trim_start().len();
    let rest = &tail[skipped..];
    at + skipped + (rest.len() - rest.trim_start_matches(char::is_alphanumeric).len())
}

impl Draft {
    pub(super) fn text(&self) -> &str {
        &self.text
    }

    pub(super) fn set_text(&mut self, text: &str) {
        self.text = text.to_owned();
        self.caret = self.text.len();
        self.anchor = None;
        self.preedit = None;
    }

    /// The draft shows marked text of an input method.
    pub(super) fn composing(&self) -> bool {
        self.preedit.is_some()
    }

    /// The text as shown: the composition sits at the caret.
    pub(super) fn shown(&self) -> String {
        match &self.preedit {
            Some(preedit) => format!("{}{preedit}{}", &self.text[..self.caret], &self.text[self.caret..]),
            None => self.text.clone(),
        }
    }

    pub(super) fn caret_shown(&self) -> usize {
        self.caret + self.preedit.as_ref().map_or(0, String::len)
    }

    pub(super) fn selection(&self) -> Option<(TextPos, TextPos)> {
        self.anchor.filter(|&anchor| anchor != self.caret).map(|anchor| (TextPos::new(0, anchor), TextPos::new(0, self.caret)))
    }

    fn selected(&self) -> Option<Range<usize>> {
        self.anchor.filter(|&anchor| anchor != self.caret).map(|anchor| anchor.min(self.caret)..anchor.max(self.caret))
    }

    /// Deletes the selected text; false when none is selected.
    fn delete_selected(&mut self) -> bool {
        let Some(range) = self.selected() else { return false };
        self.text.replace_range(range.clone(), "");
        self.caret = range.start;
        self.anchor = None;
        true
    }

    fn insert(&mut self, text: &str) {
        let text = text.replace(['\n', '\r'], "");
        self.delete_selected();
        self.anchor = None;
        self.text.insert_str(self.caret, &text);
        self.caret += text.len();
    }

    fn delete(&mut self, forward: bool, by: Granularity) {
        if self.delete_selected() {
            return;
        }
        let (from, to) = match (forward, by) {
            (false, Granularity::Word) => (word_start(&self.text, self.caret), self.caret),
            (false, Granularity::Line | Granularity::Paragraph | Granularity::Document) => (0, self.caret),
            (false, Granularity::Unit) => (previous(&self.text, self.caret), self.caret),
            (true, Granularity::Word) => (self.caret, word_end(&self.text, self.caret)),
            (true, Granularity::Line | Granularity::Paragraph | Granularity::Document) => (self.caret, self.text.len()),
            (true, Granularity::Unit) => (self.caret, next(&self.text, self.caret)),
            (_, _) => (self.caret, self.caret),
        };
        if from < to {
            self.text.replace_range(from..to, "");
            self.caret = from;
        }
        // Shift+arrows can end where they began; that anchor selects nothing and must not outlive the edit.
        self.anchor = None;
    }

    fn move_by(&mut self, step: NavMove, mods: MoveMods) {
        let to = match (step, mods.by) {
            (NavMove::Back, Granularity::Word) => word_start(&self.text, self.caret),
            (NavMove::Forward, Granularity::Word) => word_end(&self.text, self.caret),
            (NavMove::Back, _) => match (self.selected(), mods.extend) {
                (Some(range), false) => range.start,
                _ => previous(&self.text, self.caret),
            },
            (NavMove::Forward, _) => match (self.selected(), mods.extend) {
                (Some(range), false) => range.end,
                _ => next(&self.text, self.caret),
            },
            (NavMove::Start | NavMove::Up | NavMove::PageUp, _) => 0,
            (NavMove::End | NavMove::Down | NavMove::PageDown, _) => self.text.len(),
            _ => self.caret,
        };
        if mods.extend {
            self.anchor.get_or_insert(self.caret);
        } else {
            self.anchor = None;
        }
        self.caret = to;
    }

    /// Applies an editor input to the draft; false when the input does nothing to a single line.
    pub(super) fn apply(&mut self, input: EditorInput) {
        match input {
            // It takes the marked text's place: the web can send a composition's own text as typed text.
            EditorInput::Text(text) => {
                self.preedit = None;
                self.insert(&text);
            }
            EditorInput::Delete { forward, by, .. } => self.delete(forward, by),
            EditorInput::DeleteSurrounding { before, after, unit, .. } => {
                let (before, after) = (unit.chars_before(before, &self.text[..self.caret]), unit.chars_after(after, &self.text[self.caret..]));
                for _ in 0..before {
                    self.delete(false, Granularity::Unit);
                }
                for _ in 0..after {
                    self.delete(true, Granularity::Unit);
                }
            }
            // Both act on the text as shown, so a composition ends first.
            EditorInput::Move(step, mods) => {
                self.settle_composition();
                self.move_by(step, mods);
            }
            EditorInput::Select { anchor, focus, .. } => {
                self.settle_composition();
                self.anchor = Some(self.text.floor_char_boundary(anchor.byte));
                self.caret = self.text.floor_char_boundary(focus.byte);
            }
            EditorInput::Preedit { text, .. } => {
                // Marked text takes the selection's place; cancelling the composition does not bring the text back.
                if !text.is_empty() {
                    self.delete_selected();
                }
                self.preedit = Some(text.to_string()).filter(|text| !text.is_empty());
            }
            EditorInput::ImeCommit => self.preedit = None,
            EditorInput::EndComposition => self.settle_composition(),
            EditorInput::Cancel => self.anchor = None,
            _ => {}
        }
    }

    /// Takes what the input method sent for the composition in progress out of `inputs`, up to its end and wherever it
    /// stands among them, and applies it. For a caller about to do what ends the composition with its text kept: the
    /// commit would insert that text a second time. The selections still in `inputs` are of the text as shown before, and
    /// stay on their characters. Nothing is taken when no composition is in progress.
    pub(super) fn apply_composition(&mut self, inputs: &mut VecDeque<EditorInput>) {
        if !self.composing() {
            return;
        }
        let (from, to, before) = (self.caret, self.caret_shown(), self.shown());
        // The text in front of and behind the marked text, which the input method can delete from.
        let (mut head, tail) = (from, self.text.len() - from);
        while let Some(at) = inputs.iter().position(of_input_method) {
            // Behind an empty preedit most platforms send the commit.
            let commits = matches!(inputs[at], EditorInput::ImeCommit);
            if !commits && !self.composing() {
                break;
            }
            let text = usize::from(commits && matches!(inputs.get(at + 1), Some(EditorInput::Text(_))));
            for input in inputs.drain(at..=at + text) {
                self.apply(input);
                head = head.min(self.caret);
            }
            if commits {
                break;
            }
        }
        if self.shown() == before {
            return;
        }
        let now = self.caret_shown();
        let deleted_behind = tail.saturating_sub(self.text.len() - self.caret);
        for input in inputs {
            if let EditorInput::Select { anchor, focus, .. } = input {
                for end in [anchor, focus] {
                    end.byte = if end.byte >= to {
                        now + (end.byte - to).saturating_sub(deleted_behind)
                    } else if end.byte > from {
                        now
                    } else {
                        end.byte.min(head)
                    };
                }
            }
        }
    }

    /// Ends a composition in progress, its marked text kept as typed.
    pub(super) fn settle_composition(&mut self) {
        if let Some(preedit) = self.preedit.take() {
            self.insert(&preedit);
        }
    }

    /// Replaces the text from `from` (the caret when `None`) to the end with `reference` (point mode) and returns
    /// where the reference starts. A composition in progress ends first, its marked text kept as typed.
    pub(super) fn point_at(&mut self, from: Option<usize>, reference: &str) -> usize {
        self.settle_composition();
        let from = from.unwrap_or(self.caret).min(self.text.len());
        self.text.truncate(from);
        self.text.push_str(reference);
        self.caret = self.text.len();
        self.anchor = None;
        from
    }
}

/// The reference cursor of formula point mode: the cell it started at, the range it names and where in the draft the
/// reference starts.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Point {
    pub(super) anchor: CellAt<u32>,
    pub(super) range: CellRange<u32>,
    pub(super) from: usize,
}

/// The cell being edited and its draft.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct EditState {
    pub(super) mode: Mode,
    pub(super) cell: Option<CellAt<u32>>,
    pub(super) draft: Draft,
    pub(super) point: Option<Point>,
    /// End was pressed and no arrow has followed: the next arrow jumps to the edge of the data region.
    pub(super) end_mode: bool,
}

impl EditState {
    /// Whether the draft as shown, composing text included, is a formula waiting for a reference.
    pub(super) fn pointing(&self) -> bool {
        let waits = |text: &str| text.starts_with('=') && text.ends_with(|c: char| OPERATORS.contains(c));
        self.mode != Mode::Ready && (self.point.is_some() || waits(&self.draft.shown()))
    }

    pub(super) fn open(&mut self, cell: CellAt<u32>, mode: Mode, text: &str) {
        self.mode = mode;
        self.cell = Some(cell);
        self.point = None;
        self.draft.set_text(text);
    }

    pub(super) fn close(&mut self) {
        self.mode = Mode::Ready;
        self.point = None;
    }

    /// Moves the reference cursor to `to` and writes its reference into the draft. `extend` grows the range from the
    /// cell the cursor started at (Shift+arrow).
    pub(super) fn point_to(&mut self, to: CellAt<u32>, extend: bool) {
        let anchor = match (&self.point, extend) {
            (Some(point), true) => point.anchor,
            _ => to,
        };
        let range = CellRange::cells(anchor, to);
        let from = self.draft.point_at(self.point.as_ref().map(|point| point.from), &absolute_range_reference(range.clone()));
        self.point = Some(Point { anchor, range, from });
    }

    /// Before an arrow moves the reference, brings any ends past the last row or column of `space` to the nearest
    /// cells and updates the draft.
    pub(super) fn fit_point(&mut self, space: &CellSpace<'_, u32>) {
        let Some(point) = &mut self.point else { return };
        let to = CellAt::new(point.range.last, point.range.lead_column);
        let (Some(anchor), Some(end)) = (space.nearest(point.anchor), space.nearest(to)) else { return };
        if (anchor, end) != (point.anchor, to) {
            point.anchor = anchor;
            self.point_to(end, true);
        }
    }
}
