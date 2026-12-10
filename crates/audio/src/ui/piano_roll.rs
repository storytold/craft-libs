//! A piano roll: pitched rows on a time axis holding notes, ghosts and an optional level lane.

use craft_behavior::{EditEvent, Metrics, SelectionChange, Sense};
use craft_timeline::{SnapTargets, Tick, TimeRange};
use craft_ui::contract::{Bind, Common, Component, Cx, MeasureCx, NoValue, Outcome, PaintUi, Props, Role};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, StyleCx};
use egui::{Pos2, Response, Vec2};

use super::piano_keys::PianoKeys;

/// The style of a piano roll.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PianoRollStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// One note of a piano roll.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PianoNote {
    /// The note's id.
    pub id: u64,
    /// Where the note starts.
    pub start: Tick,
    /// How long the note lasts.
    pub len: Tick,
    /// The note's MIDI key.
    pub key: u8,
    /// The note's lane value, 0 to 1.
    pub level: f32,
    /// Whether the note is muted.
    pub muted: bool,
}

impl PianoNote {
    /// A note `id` of `len` at `start` on `key`.
    pub fn new(id: u64, start: Tick, len: Tick, key: u8) -> Self {
        let _ = (id, start, len, key);
        todo!("ed.E37")
    }

    /// Sets the note's lane value, 0 to 1.
    pub fn level(mut self, level: f32) -> Self {
        self.level = level;
        self
    }

    /// Sets whether the note is muted.
    pub fn muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }
}

/// What a press on the roll's grid does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum NoteTool {
    /// Places a note on a press.
    #[default]
    Draw,
    /// Places notes per cell along a drag.
    Paint,
    /// Deletes the notes a drag crosses.
    Delete,
    /// Mutes the notes a drag crosses.
    Mute,
    /// Selects the notes in a swept box.
    Select,
    /// Cuts a note at the snapped time.
    Slice,
}

/// The lower lane of a piano roll: a stem per note, editing the note's level.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct NoteLevels {
    /// Whether the lane runs from a centre line, up and down.
    pub bipolar: bool,
    /// The lane's name.
    pub name: Label,
}

impl NoteLevels {
    /// A lane named `name`, bipolar or not.
    pub fn new(name: impl Into<Label>, bipolar: bool) -> Self {
        let _ = (name.into(), bipolar);
        todo!("ed.E38")
    }
}

/// Pitched rows on the view's `TimeAxis` holding notes and ghosts, with the keys beside them, an optional level lane
/// and one Tab stop. Each note in view is a part with automation key `<key>.note<n>`, `n` its index in `notes`.
#[must_use = "show the roll"]
#[derive(Component, Props)]
pub struct PianoRoll<'a> {
    #[common]
    common: Common,
    #[allow(dead_code)] // P3(editors-w6): ed.E38
    notes: &'a [PianoNote],
    #[allow(dead_code)] // P3(editors-w6): ed.E38
    top_key: Bind<'a, f32>,
    /// The notes of other clips, drawn behind the roll's own.
    #[prop]
    #[allow(dead_code)] // P3(editors-w6): ed.E38
    ghosts: &'a [PianoNote],
    /// Whether a press on a ghost reports it.
    #[prop]
    #[allow(dead_code)] // P3(editors-w6): ed.E38
    ghosts_pickable: bool,
    /// The ids of the selected notes.
    #[prop]
    #[allow(dead_code)] // P3(editors-w6): ed.E38
    selection: &'a [u64],
    /// The tool a press on the grid uses.
    #[prop]
    #[allow(dead_code)] // P3(editors-w6): ed.E38
    tool: NoteTool,
    /// A row's height, clamped to the row tokens.
    #[prop]
    #[allow(dead_code)] // P3(editors-w6): ed.E38
    key_height: f32,
    /// The keys of the scale, from C, shaded in the rows.
    #[prop]
    #[allow(dead_code)] // P3(editors-w6): ed.E38
    scale: Option<[bool; 12]>,
    /// The time range the roll covers.
    #[prop]
    #[allow(dead_code)] // P3(editors-w6): ed.E38
    range: Option<TimeRange>,
    /// The targets a time snaps to.
    #[prop]
    #[allow(dead_code)] // P3(editors-w6): ed.E38
    snap: Option<&'a SnapTargets>,
    /// The lower level lane.
    #[prop]
    #[allow(dead_code)] // P3(editors-w6): ed.E38
    levels: Option<NoteLevels>,
    /// The keyboard cursor: a time and a key.
    #[prop]
    #[allow(dead_code)] // P3(editors-w6): ed.E38
    cursor: Option<Bind<'a, (Tick, u8)>>,
    /// Where a Shift move of the cursor started.
    #[prop]
    #[allow(dead_code)] // P3(editors-w6): ed.E38
    cursor_anchor: Option<Bind<'a, Option<(Tick, u8)>>>,
    /// Whether a note's fill runs from dim at level 0 to the full fill at 1.
    #[prop]
    #[allow(dead_code)] // P3(editors-w6): ed.E38
    shade_by_level: bool,
    /// The key gutter beside the rows.
    #[prop]
    #[allow(dead_code)] // P3(editors-w6): ed.E38
    keys: Option<PianoKeys<'a>>,
    #[allow(dead_code)] // P3(editors-w6): ed.E38
    places: Option<&'a dyn Fn(Tick, Tick) -> String>,
}

impl<'a> PianoRoll<'a> {
    /// A roll named `label` of `notes`, scrolled to `top_key`.
    pub fn new(label: impl Into<Label>, notes: &'a [PianoNote], top_key: Bind<'a, f32>) -> Self {
        let _ = (label.into(), notes, top_key);
        todo!("ed.E38")
    }

    /// Words a start and a length for a note's access name and the grid's value: the host's spoken place.
    pub fn places(mut self, place: &'a dyn Fn(Tick, Tick) -> String) -> Self {
        self.places = Some(place);
        self
    }
}

/// A change to notes the roll reports.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum NoteEdit {
    /// Moves notes in time and pitch.
    Move {
        /// The ids of the notes.
        notes: Vec<u64>,
        /// The move in time.
        dt: Tick,
        /// The move in keys.
        dkey: i16,
    },
    /// Resizes a note's end.
    Resize {
        /// The note's id.
        note: u64,
        /// Its new length.
        len: Tick,
    },
    /// Lengthens notes by a cell: the + and − keys.
    Lengthen {
        /// The ids of the notes; empty when nothing is selected or under the cursor.
        notes: Vec<u64>,
        /// One cell, negative for −.
        by: Tick,
    },
}

/// What a piano roll reported this pass.
#[non_exhaustive]
pub struct PianoRollOutput {
    /// The roll's response.
    pub response: Response,
    /// A drag's edit of notes.
    pub edit: Option<EditEvent<NoteEdit>>,
    /// A press on the empty grid: the time, the key, and whether it continues a paint.
    pub place: Option<(Tick, u8, bool)>,
    /// A change of the selection.
    pub select: Option<SelectionChange<u64>>,
    /// An Alt-click or double click on a note.
    pub open: Option<u64>,
    /// The notes to erase.
    pub erase: Vec<u64>,
    /// The note a mute press hit.
    pub mute: Option<u64>,
    /// The note a slice cut, and where.
    pub slice: Option<(u64, Tick)>,
    /// A press on a pickable ghost.
    pub ghost: Option<u64>,
    /// An edit of a note's level.
    pub level: Option<EditEvent<(u64, f32)>>,
    /// The key to sound with the note whose press sounds it (`None` from the gutter), so the host sounds it at that
    /// note's velocity; `Some(None)` releases.
    pub audition: Option<Option<(u8, Option<u64>)>>,
    /// A context request: the note under it, and where.
    pub context: Option<(Option<u64>, Pos2)>,
    /// Enter or Insert on an empty cell: the time and key.
    pub activate: Option<(Tick, u8)>,
    /// The row height the Alt zoom wheel asks for, clamped to the row tokens.
    pub key_height: Option<f32>,
}

impl Outcome for PianoRollOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl Component for PianoRoll<'_> {
    const ROLE: Role = Role::GRID;
    type Style = PianoRollStyle;
    type Output = PianoRollOutput;

    fn style(_cx: &StyleCx<'_>, _: PianoRollStyleKey) -> PianoRollStyle {
        todo!("ed.E38")
    }

    fn measure(&mut self, _cx: &MeasureCx<'_, Self>) -> Vec2 {
        todo!("ed.E38")
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint(&mut self, _ui: &mut PaintUi<'_>, _cx: &Cx<'_, Self>) {
        todo!("ed.E38")
    }

    fn finish(self, _cx: Cx<'_, Self>) -> PianoRollOutput {
        todo!("ed.E38")
    }
}
