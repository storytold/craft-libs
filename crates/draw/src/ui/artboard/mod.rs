//! The Artboard tool: [`ArtboardOverlay`] (the boards' bodies and the active board's handles, a canvas control),
//! [`ArtboardTool`] (the canvas tool for the pasteboard), [`ArtboardBar`] (the options bar's members) and
//! [`ArtboardProperties`] (the Properties section). Frames and names stay the `Pasteboard`'s; the "+" buttons are
//! [`AddBesideHandles`](crate::ui::add_beside::AddBesideHandles), shown over the active board while
//! [`ArtboardOverlayOutput::dragging`] is false and answered with [`ArtboardTool::add_beside`].
//!
//! The control and the tool report the same [`ArtboardEvent`], so the app has one handler.

use crate::geometry::artboard::{resized_keep_ratio, resized_rect};
use crate::ui::add_beside::AddSide;
use crate::ui::slice::Run;
use craft_behavior::EditEvent;
use craft_behavior::kurbo::{Point, Rect, Size, Vec2};
use craft_keymap::Mods;
use craft_theme::Srgba;
use std::sync::Arc;

mod background;
pub(crate) mod bar;
#[cfg(test)]
pub(crate) mod label_hit_area_tests;
#[cfg(test)]
pub(crate) mod label_selected_width_tests;
pub(crate) mod overlay;
#[cfg(test)]
pub(crate) mod preset_list_tests;
pub(crate) mod properties;
#[cfg(test)]
pub(crate) mod smart_guides_tests;
#[cfg(feature = "suite")]
pub(crate) mod stories;
mod tool;
mod words;

#[cfg(test)]
pub(crate) mod label_click_tests;

pub use bar::{ArtboardBar, ArtboardBarOutput, ArtboardBarTarget, ArtboardCommand};
pub use overlay::{ArtboardOverlay, ArtboardOverlayOutput, ArtboardOverlayStyle};
pub use properties::{ArtboardProperties, ArtboardPropertiesOutput};
pub use tool::ArtboardTool;
pub use words::{ArtboardToolWords, ArtboardWords};

/// An artboard's background.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum ArtboardBackground {
    /// An opaque white board.
    #[default]
    White,
    /// An opaque black board.
    Black,
    /// No fill; the checkerboard or what lies under shows through.
    Transparent,
    /// Other…: a colour asked for with a `ColorRequest`.
    Custom(Srgba),
}

/// One artboard as the control and the tool see it this pass: a read-only snapshot.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ArtboardItem {
    /// The board's name, as shown on its label.
    pub name: String,
    /// In document pixels.
    pub rect: Rect,
    /// A locked board selects but never moves or resizes (Illustrator).
    pub locked: bool,
    /// The board's fill.
    pub background: ArtboardBackground,
    /// Where the board has content, in document pixels (the app's layer bounds, or finer). Under
    /// [`ArtboardRules::move_by_label`] the overlay takes a press only on these rects (inside the board); a press
    /// inside the board off them reaches the [`ArtboardTool`], which hands the drag to the app's move tool
    /// ([`ArtboardEvent::HandOff`]).
    pub content: Vec<Rect>,
}

impl ArtboardItem {
    /// An unlocked white board named `name` at `rect`.
    pub fn new(name: impl Into<String>, rect: Rect) -> Self {
        ArtboardItem { name: name.into(), rect, locked: false, background: ArtboardBackground::White, content: Vec::new() }
    }
}

/// A size preset of the options bar and the Properties section: the app's list; the library has no preset data.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ArtboardPreset {
    /// The name the preset menu shows.
    pub name: String,
    /// In document pixels.
    pub size: Size,
    /// The preset starts a group: the Size list draws a separator line before it ([`ArtboardPreset::separated`]).
    pub separated: bool,
}

impl ArtboardPreset {
    /// A preset named `name` of `size`.
    pub fn new(name: impl Into<String>, size: Size) -> Self {
        ArtboardPreset { name: name.into(), size, separated: false }
    }

    /// The preset is the first of a group: the Size list draws a separator line before it (after Custom, for the
    /// first preset).
    #[must_use]
    pub fn separated(mut self) -> Self {
        self.separated = true;
        self
    }
}

/// The Size list's entries: Custom (`None`), then each preset as its index, with a separator before each preset that
/// starts a group.
pub(crate) fn preset_entries(custom: craft_ui::runtime::env::Label, presets: &[ArtboardPreset]) -> Vec<craft_ui::contract::Entry<Option<usize>>> {
    let mut entries = vec![craft_ui::contract::Entry::new(None, custom)];
    for (i, preset) in presets.iter().enumerate() {
        if preset.separated {
            entries.push(craft_ui::contract::Entry::separator());
        }
        entries.push(craft_ui::contract::Entry::new(Some(i), preset.name.clone()));
    }
    entries
}

/// The preset the Size list shows for `size`: the one named `name` (the target's stored preset) when it has that
/// size, else the first preset of that size, else none (Custom). Two presets may share a size.
pub(crate) fn current_preset(presets: &[ArtboardPreset], size: Size, name: Option<&str>) -> Option<usize> {
    let named = name.and_then(|name| presets.iter().position(|preset| preset.name == name && preset.size == size));
    named.or_else(|| presets.iter().position(|preset| preset.size == size))
}

/// The preset a Size pick committed this pass (a click, Enter, Tab, or the end of a wheel run over the closed field):
/// a previewed row, which Escape may still cancel, is none, and neither is Custom.
fn committed_preset(events: &craft_behavior::EditEvents<Option<usize>>, presets: &[ArtboardPreset]) -> Option<usize> {
    events.committed().copied().flatten().filter(|&i| i < presets.len())
}

/// What a Size pick reports in one pass.
pub(crate) struct PickedSize {
    /// The pick as size events, each carrying the size of its own preset; `before` is the size shown when the pick began.
    pub(crate) size: craft_behavior::EditEvents<Size>,
    /// The preset the pick committed this pass ([`committed_preset`]).
    pub(crate) preset: Option<usize>,
}

/// What the Size field edits in one pass.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PickTarget<'a> {
    /// The shown size.
    size: Size,
    /// The name of the preset the target is stored under.
    preset: Option<&'a str>,
    /// The board's name and top-left corner; `None` for the next board to place.
    board: Option<(&'a str, Point)>,
    /// The app's key for the target (`edit_target` of the bar and the section).
    key: Option<egui::IdSalt>,
}

impl<'a> PickTarget<'a> {
    /// The selected `board`, stored under `preset`.
    pub(crate) fn board(board: &'a ArtboardItem, preset: Option<&'a str>) -> Self {
        let rect = board.rect.abs();
        PickTarget { size: rect.size(), preset, board: Some((&board.name, rect.origin())), key: None }
    }

    /// The next board to place, of `size`, stored under `preset`.
    pub(crate) fn next(size: Size, preset: Option<&'a str>) -> Self {
        PickTarget { size, preset, board: None, key: None }
    }

    /// The same target under the app's `key`.
    pub(crate) fn keyed(mut self, key: Option<egui::IdSalt>) -> Self {
        self.key = key;
        self
    }
}

/// `field` with the app's key for the board, when it gave one.
pub(crate) fn targeted(field: craft_ui::text::NumberField<'_>, key: Option<egui::IdSalt>) -> craft_ui::text::NumberField<'_> {
    match key {
        Some(key) => field.edit_target(key),
        None => field,
    }
}

/// The target a pick ran on in the latest pass.
#[derive(Clone, Debug)]
struct Seen {
    size: Size,
    board: Option<(String, Point)>,
    key: Option<egui::IdSalt>,
}

impl Seen {
    fn of(target: &PickTarget<'_>) -> Self {
        Seen { size: target.size, board: target.board.map(|(name, corner)| (name.to_owned(), corner)), key: target.key }
    }
}

/// A running Size pick, as the Size field remembers it between passes.
#[derive(Clone, Debug)]
struct Preview {
    /// The target the pick runs on.
    seen: Seen,
    /// The entry the keys or the wheel reached: a preset's index, or `None` for Custom.
    entry: Option<usize>,
    /// The target's last observed stored preset, listed or not.
    preset: Option<String>,
    /// A preset committed in the same pass that began this pick, until the app reports it back.
    pending_preset: Option<String>,
    /// The size shown when the pick began: what an app that applies only commits keeps showing, and what a cancel
    /// restores.
    start: Size,
    /// The size of the latest previewed preset: what an app that applies the preview shows.
    applied: Size,
}

impl Preview {
    /// Whether the pick runs on `target`: a selected board both times or the next board both times, and the same one.
    /// It is stored under a name the pick knows: another stored preset is a change of the app's own. The app's key tells
    /// two boards apart when it gives one. Without a key the same board has the same name and corner. Its corner may
    /// move only in the pass in which the app applies the previewed size, as far as that resize moves it.
    fn runs_on(&self, target: &PickTarget<'_>) -> bool {
        let seen = &self.seen;
        let same_board = match (&seen.board, target.board) {
            _ if seen.key != target.key => false,
            (Some(_), Some(_)) if seen.key.is_some() => true,
            (Some((name, corner)), Some((now, at))) => {
                name == now && (*corner == at || (target.size == self.applied && moved_by_resize(at - *corner, seen.size - target.size)))
            }
            (None, None) => true,
            _ => false,
        };
        same_board && (self.preset.as_deref() == target.preset || self.pending_preset.as_deref().is_some_and(|name| Some(name) == target.preset))
    }
}

/// Whether a board that got smaller by `shrunk` can have its corner moved by `shift`: a resize about any point of the
/// board moves the corner by a share of the change of each side, to the whole pixel an app may round it to.
fn moved_by_resize(shift: Vec2, shrunk: Size) -> bool {
    let within = |shift: f64, shrunk: f64| (shrunk.min(0.0) - 1.0..=shrunk.max(0.0) + 1.0).contains(&shift);
    shrunk != Size::ZERO && within(shift.x, shrunk.width) && within(shift.y, shrunk.height)
}

/// The preset a running Size pick previews (the keys or the wheel reached it, nothing is committed yet), kept under
/// the Size field while the pick runs, with the size the pick began at and the name the target was stored under.
#[derive(Clone, Debug, Default)]
pub(crate) struct PreviewedPreset {
    preview: Option<Preview>,
    /// How many picks ended because the app changed the target under them.
    switches: u32,
}

impl PreviewedPreset {
    /// Follows the target into this pass, before the select reads its input: a pick that ran on another target is
    /// forgotten. Returns the select's edit target, which changes with the app's key and with each such switch, so the
    /// select ends its gesture and none of it reaches the new target.
    pub(crate) fn edit_target(&mut self, target: &PickTarget<'_>) -> (Option<egui::IdSalt>, u32) {
        if self.preview.take_if(|preview| !preview.runs_on(target)).is_some() {
            self.switches = self.switches.wrapping_add(1);
        }
        if let Some(preview) = self.preview.as_mut()
            && preview.pending_preset.as_deref().is_some_and(|name| Some(name) == target.preset)
        {
            preview.preset = preview.pending_preset.take();
        }
        (target.key, self.switches)
    }

    /// The entry Size shows: the previewed one (a preset, or Custom) while the shown size is one the pick can have
    /// produced, else [`current_preset`]. An app that resizes on the preview shows the previewed preset's size; one
    /// that resizes only on a commit keeps showing the size the pick began at. In both the given value must stay the
    /// select's own proposal, or the select takes it as the app changing the value and ends the pick. An app that
    /// resizes on the preview has not stored the name yet, so the second preset of a size would otherwise read back as
    /// the first. Call [`edit_target`](Self::edit_target) first: it drops a preview made on another target.
    pub(crate) fn shown(&self, presets: &[ArtboardPreset], target: PickTarget<'_>) -> Option<usize> {
        let size = target.size;
        let held = self.preview.as_ref().filter(|preview| {
            let listed = preview.entry.is_none_or(|i| i < presets.len());
            let reached = size == preview.start
                || size == preview.applied
                || preview.entry.and_then(|i| presets.get(i)).is_some_and(|preset| preset.size == size);
            listed && reached
        });
        match held {
            Some(preview) => preview.entry,
            None => current_preset(presets, size, target.preset),
        }
    }

    /// Follows the pass's Size events, made on `target`: a proposal is the preview; a commit or a cancel ends it.
    /// Returns the events as size events, and the preset the pick committed this pass.
    ///
    /// Every event is mapped by its own value. The pick's `before` is the size it began at, which a gesture that began
    /// on Custom has no preset to give. A cancel is forwarded whether or not the pass carries a value, so an app that
    /// applied the preview gets its size back. A commit of Custom has no size: it ends the pick like a cancel, with
    /// the size the pick began at, and a proposal of Custom carries none.
    pub(crate) fn follow(
        &mut self,
        events: &craft_behavior::EditEvents<Option<usize>>,
        presets: &[ArtboardPreset],
        target: PickTarget<'_>,
    ) -> PickedSize {
        use craft_behavior::{CancelReason, Mixed};
        let PickTarget { size, preset: name, .. } = target;
        let held = self.preview.as_ref();
        let mut start = held.map_or(size, |preview| preview.start);
        let mut applied = held.map_or(size, |preview| preview.applied);
        let sized = |entry: Option<usize>| entry.and_then(|i| presets.get(i)).map(|preset| preset.size);
        let mut mapped = craft_behavior::EditEvents::new();
        for event in events.iter().cloned() {
            match event {
                EditEvent::Begin { id, label, doc_key, .. } => {
                    (start, applied) = (size, size);
                    mapped.push(EditEvent::begin(id, Mixed::Same(start), label, doc_key));
                }
                EditEvent::Update { id, value, .. } => {
                    if let Some(size) = sized(value) {
                        applied = size;
                        mapped.push(EditEvent::update(id, size));
                    }
                }
                EditEvent::Commit { id, after, .. } => match sized(after) {
                    Some(after) => mapped.push(EditEvent::commit(id, Mixed::Same(start), after)),
                    None => mapped.push(EditEvent::cancel(id, CancelReason::Unchanged, Some(Mixed::Same(start)))),
                },
                EditEvent::Cancel { id, reason, before, .. } => {
                    mapped.push(EditEvent::cancel(id, reason, before.map(|_| Mixed::Same(start))));
                }
                EditEvent::Set { after, label, doc_key, .. } => {
                    if let Some(after) = sized(after) {
                        mapped.push(EditEvent::set(Mixed::Same(start), after, label, doc_key));
                    }
                }
                _ => {}
            }
        }
        let preset = committed_preset(events, presets);
        if let Some(EditEvent::Update { value, .. }) = events.last() {
            let pending_preset = preset.map(|i| presets[i].name.clone()).or_else(|| self.preview.take().and_then(|preview| preview.pending_preset));
            self.preview = Some(Preview { seen: Seen::of(&target), entry: *value, preset: name.map(str::to_owned), pending_preset, start, applied });
        } else if events.ended().is_some() {
            self.preview = None;
        } else if let Some(preview) = self.preview.as_mut() {
            preview.seen = Seen::of(&target);
        }
        PickedSize { size: mapped, preset }
    }
}

/// Which product's rules the control and the tool follow.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ArtboardRules {
    /// The "+" buttons beside the selected board.
    pub plus_buttons: bool,
    /// Shift-click toggles a board in the selection; Shift-drag on the pasteboard is a marquee over boards; Shift-drag
    /// inside a board draws a new one, except under [`move_by_label`](Self::move_by_label), where a press inside a
    /// board off its content hands over, Shift or not.
    pub multi_select: bool,
    /// A double click inside a board reports `OpenOptions` (Illustrator's Artboard Options).
    pub open_on_double_click: bool,
    /// A click on an object outside the boards fits an artboard to it (`FitObject`).
    pub fit_object: bool,
    /// Alt-drag inside a board moves a copy.
    pub alt_copies: bool,
    /// Esc with no drag leaves the tool (`Leave`).
    pub escape_leaves: bool,
    /// The arrow step in document pixels (the app's keyboard increment); Shift ten times.
    pub arrow_step: f64,
    /// A drag on a board's name label moves the board; a press inside a board off its
    /// [`content`](ArtboardItem::content) goes to the [`ArtboardTool`], which reports [`ArtboardEvent::HandOff`]
    /// instead of moving the board, with any modifier: the hand-over wins over [`multi_select`](Self::multi_select)'s
    /// Shift-drag inside a board. A click outside the boards goes there too ([`ArtboardEvent::HandOffClick`]).
    pub move_by_label: bool,
}

impl ArtboardRules {
    /// Photoshop's: "+" buttons, a click selects one board, a board moves by its name label.
    pub const PHOTOSHOP: ArtboardRules = ArtboardRules {
        plus_buttons: true,
        multi_select: false,
        open_on_double_click: false,
        fit_object: false,
        alt_copies: false,
        escape_leaves: false,
        arrow_step: 1.0,
        move_by_label: true,
    };
    /// Illustrator's: no "+" buttons, multi-select and marquee, a double click opens Options, fit to an object, Alt
    /// copies, Esc leaves.
    pub const ILLUSTRATOR: ArtboardRules = ArtboardRules {
        plus_buttons: false,
        multi_select: true,
        open_on_double_click: true,
        fit_object: true,
        alt_copies: true,
        escape_leaves: true,
        arrow_step: 1.0,
        move_by_label: false,
    };

    /// These rules with the app's keyboard increment.
    #[must_use]
    pub fn arrow_step(mut self, step: f64) -> Self {
        self.arrow_step = step;
        self
    }
}

impl Default for ArtboardRules {
    fn default() -> Self {
        ArtboardRules::PHOTOSHOP
    }
}

/// What the control and the tool report.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ArtboardEvent {
    /// A new board: `Begin` past the click slop, `Update`, `Commit` with its pixel rect, `Cancel`.
    Draw(EditEvent<Rect>),
    /// A release inside the click slop on the pasteboard while placing: a board of the placing size at
    /// the click, rounded to whole pixels.
    #[non_exhaustive]
    Place {
        /// The board's pixel rect.
        rect: Rect,
    },
    /// The selected boards moving by an offset in whole pixels (with their contents); `copy` for an Alt-drag.
    #[non_exhaustive]
    Move {
        /// Indices of the moved boards.
        indices: Vec<usize>,
        /// The gesture and the offset in whole pixels.
        event: EditEvent<Vec2>,
        /// Whether the boards are copied rather than moved.
        copy: bool,
    },
    /// Board `index` resized by a handle (contents stay): its new pixel rect.
    #[non_exhaustive]
    Resize {
        /// Index of the resized board.
        index: usize,
        /// The gesture and the new pixel rect.
        event: EditEvent<Rect>,
    },
    /// A "+" button: a board of the same size beside board `index`; `copy` (Alt) with
    /// its contents.
    #[non_exhaustive]
    AddBeside {
        /// Index of the board the new one goes beside.
        index: usize,
        /// Which side of that board.
        side: AddSide,
        /// Whether the contents are copied too.
        copy: bool,
    },
    /// The selection changed to `indices` (empty: none).
    #[non_exhaustive]
    Select {
        /// The newly selected boards.
        indices: Vec<usize>,
        /// The modifiers held at the click.
        mods: Mods,
    },
    /// Delete removed the selected boards.
    #[non_exhaustive]
    Delete {
        /// Indices of the removed boards.
        indices: Vec<usize>,
    },
    /// Enter, or a double click inside a board under [`ArtboardRules::open_on_double_click`]: Artboard Options.
    #[non_exhaustive]
    OpenOptions {
        /// Index of the board whose options open.
        index: usize,
    },
    /// Illustrator: a click on an object outside the boards: fit a board to the object at `at`.
    #[non_exhaustive]
    FitObject {
        /// The clicked point, in document space.
        at: Point,
    },
    /// Illustrator: Esc with no drag: the app returns to its selection tool.
    Leave,
    /// Under [`ArtboardRules::move_by_label`]: a press of the [`ArtboardTool`] inside board `index` off its content.
    /// The tool keeps the press open and does nothing more with it: the app makes its move tool current, and that
    /// tool takes the drag from `at` as a press with `mods`. Neither the tool nor the overlay selects or moves the
    /// board.
    #[non_exhaustive]
    HandOff {
        /// Index of the pressed board.
        index: usize,
        /// The pressed point, in document space.
        at: Point,
        /// The modifiers held at the press.
        mods: Mods,
    },
    /// Under [`ArtboardRules::move_by_label`]: a click of the [`ArtboardTool`] on the pasteboard, with no drag and no
    /// board being placed. The app makes its move tool current and answers the click at `at` as that tool's own.
    #[non_exhaustive]
    HandOffClick {
        /// The pressed point, in document space, unsnapped.
        at: Point,
        /// The modifiers held at the press.
        mods: Mods,
    },
}

/// The board state the control and the tool act on for a key.
pub(crate) struct Boards<'a> {
    pub(crate) items: &'a [ArtboardItem],
    pub(crate) selected: &'a [usize],
}

impl Boards<'_> {
    /// The active board: the first selected one this pass's boards still have.
    pub(crate) fn active(&self) -> Option<usize> {
        self.selected.first().copied().filter(|&i| i < self.items.len())
    }

    /// The selected boards that exist and are not locked.
    pub(crate) fn movable(&self) -> Vec<usize> {
        self.selected.iter().copied().filter(|&i| self.items.get(i).is_some_and(|b| !b.locked)).collect()
    }
}

pub(crate) fn overlaps(a: Rect, b: Rect) -> bool {
    let (a, b) = (a.abs(), b.abs());
    a.x0 <= b.x1 && a.x1 >= b.x0 && a.y0 <= b.y1 && a.y1 >= b.y0
}

/// What a key asks of the selected boards.
pub(crate) enum KeyAct {
    /// An arrow key: the direction in document space (a unit step per axis) and the modifiers.
    Nudge {
        direction: Vec2,
        mods: Mods,
    },
    Delete,
    Submit,
}

/// The events of a key on the selected boards: the one rule the control's focused board and the tool share. Arrows
/// move the selected boards by the rules' step (Shift ten times), Alt and the arrows resize from the end edges, Delete
/// removes the selection, Enter opens the options.
pub(crate) fn key_events(boards: &Boards<'_>, rules: &ArtboardRules, act: KeyAct, words: &ArtboardToolWords) -> Vec<ArtboardEvent> {
    let Some(active) = boards.active() else { return Vec::new() };
    match act {
        KeyAct::Delete => {
            let indices = boards.selected.iter().copied().filter(|&i| i < boards.items.len()).collect();
            vec![ArtboardEvent::Delete { indices }]
        }
        KeyAct::Submit => vec![ArtboardEvent::OpenOptions { index: active }],
        KeyAct::Nudge { direction, mods } => {
            let step = rules.arrow_step * if mods.shift { 10.0 } else { 1.0 };
            let by = direction * step;
            if mods.alt {
                // The end edges (right, bottom) move; a locked board stays.
                let board = &boards.items[active];
                if board.locked {
                    return Vec::new();
                }
                let handle = if by.x == 0.0 { [0, 1] } else { [1, 0] };
                let rect = resized_rect(board.rect, handle, by, false);
                let event = Run::set(words.resize_board.as_str().into(), board.rect, rect);
                vec![ArtboardEvent::Resize { index: active, event }]
            } else {
                let indices = boards.movable();
                if indices.is_empty() {
                    return Vec::new();
                }
                let event = Run::set(words.move_board.as_str().into(), Vec2::ZERO, by);
                vec![ArtboardEvent::Move { indices, event, copy: false }]
            }
        }
    }
}

/// Puts `items` where the one-step moves and resizes of `events` leave them: a second key in one pass starts from there.
pub(crate) fn follow(items: &mut [ArtboardItem], events: &[ArtboardEvent]) {
    for event in events {
        match event {
            ArtboardEvent::Move { indices, event: EditEvent::Set { after, .. }, copy: false } => {
                for &index in indices {
                    if let Some(board) = items.get_mut(index) {
                        board.rect = board.rect + *after;
                    }
                }
            }
            ArtboardEvent::Resize { index, event: EditEvent::Set { after, .. } } => {
                if let Some(board) = items.get_mut(*index) {
                    board.rect = *after;
                }
            }
            _ => {}
        }
    }
}

/// `rect` resized by `handle` dragged by `by`: Shift on a corner keeps the proportions, Alt resizes about the centre.
pub(crate) fn resized(rect: Rect, handle: [i8; 2], by: Vec2, mods: Mods) -> Rect {
    if mods.shift { resized_keep_ratio(rect, handle, by, mods.alt) } else { resized_rect(rect, handle, by, mods.alt) }
}

/// The label of an undo step.
pub(crate) fn label(word: &craft_ui::runtime::env::Label) -> Arc<str> {
    word.as_str().into()
}
