//! A piano roll: pitched rows on a time axis holding notes, ghosts and an optional level lane.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::ops::RangeInclusive;
use std::sync::Arc;

use craft_behavior::{
    Axis, CursorIcon, EditEvent, GestureId, Granularity, HitLevel, HitPriority, Input, Intent, Metrics, Mixed, MoveMods, NavMove, PartKey,
    PointerButton, PressCancel, PressPhase, PressState, Proposal, SelectionChange, Sense,
};
use craft_keymap::{Chord, Key, Mods};
use craft_theme::{Contrast, Opacity, Rgba, over};
use craft_timeline::ui::{
    CellMove, TimeAxis, TimeKeys, TimelineLook, TimelineRuler, TimelineRulerResponse, cell_cursor, time_axis, time_divisions, time_keys,
};
use craft_timeline::{ClipEdge, ClipId, EdgeZones, SnapTargets, Tick, TimeDivisions, TimeRange, edge_at, snap_floor, snap_time_except};
use craft_ui::buttons::{Button, ButtonOutput};
use craft_ui::contract::{
    Access, Bind, Common, Component, Cx, Focus as _, GridPlace, MeasureCx, Name, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Props,
    Remember as _, Role,
};
use craft_ui::primitives::{Draw, PaintShape, StrokeWidth, TextRun};
use craft_ui::runtime::commands::FireSource;
use craft_ui::runtime::edit::next_gesture_id;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::{ActivateKeys, KeyUse, NudgeMods};
use craft_ui::style::{ComponentStyle, DataColor, RuleKind, StyleColor, StyleCx, TypeRole, within};
use egui::{CornerRadius, Pos2, Rangef, Rect, Response, Vec2, pos2};

use super::piano_keys::{KeyEdge, PianoKeys, PitchRows, is_black, note_name, row_edge};

/// The most cells a Paint drag places in one pass, however far the pointer jumped.
const PAINT_BURST: usize = 64;

/// The grid under the notes: a press on it places, paints, sweeps or picks, by the tool.
const GRID: PartKey = PartKey::new("grid");
/// A note in view, at its index in `notes`.
const NOTE: PartKey = PartKey::new("note");
/// A pickable ghost, at its index in `ghosts`.
const GHOST: PartKey = PartKey::new("ghost");
/// The level lane under the grid.
const LANE: PartKey = PartKey::new("lane");

const ALT_LEFT: Chord = Chord::new(Mods::ALT, Key::Left);
const ALT_RIGHT: Chord = Chord::new(Mods::ALT, Key::Right);
const ALT_UP: Chord = Chord::new(Mods::ALT, Key::Up);
const ALT_DOWN: Chord = Chord::new(Mods::ALT, Key::Down);
const INSERT: Chord = Chord::new(Mods::NONE, Key::Insert);
const PLUS: Chord = Chord::new(Mods::NONE, Key::Plus);
const EQUALS: Chord = Chord::new(Mods::NONE, Key::Equals);
const MINUS: Chord = Chord::new(Mods::NONE, Key::Minus);
/// The chords the cell cursor takes while the roll has the focus: Alt+arrows move notes (the key table would make
/// Alt+Up and Alt+Down an open and a close), Insert places like Enter, and + (or =, its unshifted key) and − lengthen.
const CLAIMS: [Chord; 8] = [ALT_LEFT, ALT_RIGHT, ALT_UP, ALT_DOWN, INSERT, PLUS, EQUALS, MINUS];

/// The style of a piano roll.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PianoRollStyle {
    /// The least size. The roll fills its whole rect: padding only makes it larger, and it has no gap.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The end grab of a note, through craft-timeline's clip edge rule: `size.hit.grab`, with no roll zone.
    pub zones: EdgeZones,
    /// How near a snap target a dragged time must be to snap, and a press to a stem to edit its note.
    pub reach: f32,
    /// A row's height unless the host gives one. Once an app changes a limit, the two hold it.
    pub row_height: f32,
    /// The least row height, for the host's and the zoom wheel.
    pub row_least: f32,
    /// The greatest row height, for the host's and the zoom wheel; `row_least` stands where the two cross.
    pub row_most: f32,
    #[style(closed = "the limits by the tokens, which tell whether an app changed them: set `row_least` and `row_most`")]
    own_limits: (f32, f32),
    /// The level lane's height.
    pub lane: f32,
    /// The least room of the grid, beside the keys and between the ruler and the lane.
    pub room: Vec2,
    /// The minimum spacing of time divisions, as in the timeline.
    pub grid_gap: f32,
    /// Show the first bar line and distinguish subdivisions from beats on the music canvas.
    pub music_grid: bool,
    /// The least width and height of a note, inside its insets, that prints the note's pitch name.
    pub name_room: Vec2,
    /// How far a pitch name stands in from the ends of its note.
    pub name_inset: f32,
    /// The radius of a stem's head.
    pub stem_radius: f32,
    /// The share a muted note, and a note at level 0 under level shading, is faded to.
    pub dim: f32,
    /// A row of the roll: the plain keys.
    pub row: StyleColor,
    /// A black key or a key outside the scale.
    pub shaded: StyleColor,
    /// The level lane's floor: `surface.sunken`.
    pub sunken: StyleColor,
    /// The line at each octave and the lane's lines.
    pub divider: StyleColor,
    /// The grid outside the roll's time range.
    pub scrim: StyleColor,
    /// A ghost note's fill, painted at `ghost_opacity`.
    pub ghost: StyleColor,
    /// The opacity of a ghost note.
    pub ghost_opacity: f32,
    /// How far a ghost note stops short of its end and its bottom edge, to stand apart from its neighbours: 0 but under [`TimelineLook::Music`].
    pub ghost_gap: f32,
    /// A note's fill and a stem's ink, where the host gives the note no colour: `accent.fill`.
    pub note: StyleColor,
    /// The pitch name on a note in `note`'s colour: change the two together.
    pub name_ink: StyleColor,
    /// The edge of a selected note or a held resize, visible against the pitch rows.
    pub selected: StyleColor,
    /// The outline of a note that is not selected.
    pub outline: StyleColor,
    /// The Select tool's box.
    pub marquee: StyleColor,
    /// The cell cursor's ring.
    #[style(focus)]
    pub cursor: StyleColor,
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
    /// Velocity for note shading, independent of the value edited in the lane. Defaults to the lane value.
    pub velocity: Option<f32>,
    /// Whether the note is muted.
    pub muted: bool,
    /// The note's group in [the roll's palette](PianoRoll::color_groups), counting from one. Zero keeps the channel colour.
    pub color_group: u8,
}

impl PianoNote {
    /// A note `id` of `len` at `start` on `key`, at the full level and not muted.
    pub fn new(id: u64, start: Tick, len: Tick, key: u8) -> Self {
        Self { id, start, len, key, level: 1.0, velocity: None, muted: false, color_group: 0 }
    }

    /// Sets the note's lane value, 0 to 1.
    pub fn level(mut self, level: f32) -> Self {
        self.level = level;
        self
    }

    /// Shade this note by its velocity (0 to 1) even when the lane edits a different value.
    pub fn velocity(mut self, velocity: f32) -> Self {
        self.velocity = velocity.is_finite().then_some(velocity.clamp(0.0, 1.0));
        self
    }

    /// Sets whether the note is muted.
    pub fn muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }

    /// Give this note a named colour from [the roll's palette](PianoRoll::color_groups).
    /// Zero or a group absent from the palette keeps the channel colour and ordinary access name.
    pub fn color_group(mut self, group: u8) -> Self {
        self.color_group = group;
        self
    }

    /// The same entry supplies the note's paint and its spoken group.
    fn group<'a>(&self, palette: &'a [(DataColor, String)]) -> Option<&'a (DataColor, String)> {
        palette.get(usize::from(self.color_group.checked_sub(1)?))
    }

    /// The time the note covers.
    fn span(&self) -> TimeRange {
        TimeRange::new(self.start, self.len)
    }

    /// Whether the note sounds at `t` on `key`; a note of no length still holds its start.
    fn holds(&self, t: Tick, key: u8) -> bool {
        self.key == key && self.start <= t && t < self.start + self.len.max(Tick(1))
    }
}

/// Who runs the editing keys of the cell cursor: placing or picking at the cursor (Insert, Enter), moving notes
/// (Alt+arrows), lengthening and shortening (+, =, −) and deleting (Delete, Backspace).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum EditKeys {
    /// The roll's own chords, reported as `activate`, `select`, `edit` and `erase`.
    #[default]
    Own,
    /// The host's commands: the roll takes none of these keys, so they reach the shortcut dispatcher, where the host
    /// binds rebindable commands in its command scope around the roll and runs them at the cursor it binds. The cursor
    /// moves and Shift selection stay the roll's.
    Commands,
}

/// The arrow modifiers the cursor acts on when the host runs the editing keys: every combination without Alt, so
/// Alt+arrows reach the host's commands.
const NO_ALT: NudgeMods = NudgeMods::NONE
    .with(Mods::NONE)
    .with(Mods::SHIFT)
    .with(Mods::CMD)
    .with(Mods { shift: true, ..Mods::CMD })
    .with(Mods { ctrl: true, ..Mods::NONE })
    .with(Mods { ctrl: true, shift: true, ..Mods::NONE })
    .with(Mods { ctrl: true, ..Mods::CMD })
    .with(Mods { ctrl: true, shift: true, ..Mods::CMD });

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
    /// Cuts the note a click lands on, or every note of the rows a vertical drag spans, at the snapped time.
    Slice,
}

impl NoteTool {
    /// Whether a press with the tool picks, moves and sounds the note under it.
    fn handles_notes(self) -> bool {
        matches!(self, NoteTool::Draw | NoteTool::Paint | NoteTool::Select)
    }

    /// Whether the tool acts on what a drag crosses. Its press lands on the grid, so a note the host removes under the
    /// pointer does not end the press.
    fn sweeps(self) -> bool {
        matches!(self, NoteTool::Delete | NoteTool::Mute | NoteTool::Slice)
    }
}

/// The lower lane of a piano roll: a stem per note, editing the note's level.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct NoteLevels {
    /// Whether the lane runs from a centre line, up and down.
    pub bipolar: bool,
    /// The lane's name.
    pub name: Label,
    prefer_selected_stem: bool,
}

impl NoteLevels {
    /// A lane named `name`, bipolar or not.
    pub fn new(name: impl Into<Label>, bipolar: bool) -> Self {
        Self { bipolar, name: name.into(), prefer_selected_stem: false }
    }

    /// Among overlapping stems, prefer a selected note, then the handle
    /// nearest the press. By default the first note at a start wins.
    pub fn prefer_selected_stem(mut self, prefer: bool) -> Self {
        self.prefer_selected_stem = prefer;
        self
    }
}

/// The roll's rows: where the top key's row starts and how high a row is. Notes, ghosts, the cursor and the gutter
/// (through `PitchRows`) all place keys with it.
#[derive(Clone, Copy, Debug)]
struct Rows {
    /// The y of the top edge of the top key's row.
    top: f32,
    /// The key at the top, in rows; fractional while scrolled between rows.
    top_key: f32,
    /// A row's height.
    height: f32,
    /// The lowest key.
    lo: u8,
    /// The highest key.
    hi: u8,
    /// Whether the gutter's range takes the entire height of the pitch grid.
    fitted: bool,
}

impl Rows {
    /// The y of the top edge of `key`'s row.
    fn y_of(&self, key: u8) -> f32 {
        self.top + (self.top_key - f32::from(key)) * self.height
    }

    /// The key whose row holds `y`: row `k` spans `y_of(k)..y_of(k) + height`, so the key is
    /// `ceil(top_key - (y - top) / height)`, held to the keys the rows cover.
    fn key_at(&self, y: f32) -> u8 {
        let key = (self.top_key - (y - self.top) / self.height).ceil();
        if key.is_finite() { key.clamp(f32::from(self.lo), f32::from(self.hi)) as u8 } else { self.hi }
    }

    /// The visible portion of a key. Check the pitch first in a fitted grid, since a rounded
    /// edge could otherwise reveal a sliver of the adjacent hidden note.
    fn span(&self, key: u8, area: Rangef) -> Option<Rangef> {
        if self.fitted && !(self.lo..=self.hi).contains(&key) {
            return None;
        }
        let top = self.y_of(key);
        let span = Rangef::new(top.max(area.min), (top + self.height).min(area.max));
        (span.max > span.min).then_some(span)
    }

    /// Rows in the viewport, including the fraction needed to bring the last key flush with the bottom.
    fn visible(&self, height: f32) -> f32 {
        (height / self.height).max(1.0)
    }

    /// `top_key` held so the rows fill the view: the top at most the highest key, and the lowest key no higher than
    /// the bottom row.
    fn clamp_top(&self, top_key: f32, view: f32) -> f32 {
        let hi = f32::from(self.hi);
        let least = (f32::from(self.lo) + self.visible(view) - 1.0).min(hi);
        top_key.clamp(least, hi)
    }
}

/// Where the roll's pieces stand in its rect.
#[derive(Clone, Copy, Debug)]
struct Layout {
    /// The ruler over the grid's columns, from the grid's left edge; of no height without a ruler.
    ruler: Rect,
    /// The key gutter, at the leading edge.
    gutter: Rect,
    /// The note grid; its left edge is the time area's.
    grid: Rect,
    /// The level lane under the grid.
    lane: Option<Rect>,
    /// The lane's corner under the gutter, beside the lane: the host's button.
    corner: Option<Rect>,
    /// The rows of the grid and the gutter.
    rows: Rows,
}

impl Layout {
    /// The part of `note` that shows in the grid; none for a note out of view.
    fn shown(&self, note: &PianoNote, axis: &TimeAxis) -> Option<Rect> {
        let y = self.rows.span(note.key, self.grid.y_range())?;
        let left = self.grid.left();
        let rect = Rect::from_min_max(pos2(axis.x_of(note.start, left), y.min), pos2(axis.x_of(note.start + note.len, left), y.max));
        Some(rect.intersect(self.grid)).filter(|rect| rect.is_positive())
    }
}

/// What the pass's gesture code reads of the view and the style.
#[derive(Clone, Copy, Debug)]
struct Seen {
    axis: TimeAxis,
    layout: Layout,
    /// How near a snap target a dragged time must be to snap, and a press to a stem to edit its note.
    reach: f32,
    /// The end grab of a note.
    zones: EdgeZones,
}

/// A body drag: the notes that move with the pressed note, and where the pressed note stood.
#[derive(Clone, Debug, Default, PartialEq)]
struct Grab {
    /// The notes that move.
    notes: Vec<u64>,
    /// The pressed note.
    note: u64,
    /// The pressed note's start before the drag.
    start: Tick,
    /// The pressed note's key before the drag.
    key: u8,
    /// Where the press began.
    origin: Pos2,
}

impl Grab {
    /// The edit before the drag moved anything.
    fn before(&self) -> NoteEdit {
        NoteEdit::Move { notes: self.notes.clone(), dt: Tick::ZERO, dkey: 0 }
    }
}

/// The running press of the grid, the notes or the lane, kept in the press slot for the press's length.
#[derive(Clone, Debug, Default, PartialEq)]
enum Hold {
    /// No gesture runs.
    #[default]
    Idle,
    /// A body drag moving notes by the pressed note's move.
    Move {
        /// The gesture.
        id: GestureId,
        /// What the drag moves.
        grab: Grab,
        /// The key the drag sounds now.
        sounding: u8,
    },
    /// An end drag resizing `notes` by the grabbed note's change.
    Resize {
        /// The gesture.
        id: GestureId,
        /// The notes it took hold of: the selection when the grabbed note is in it, else that note.
        notes: Vec<u64>,
        /// The grabbed note.
        note: u64,
        /// The grabbed note's start.
        start: Tick,
        /// The grabbed note's length before the drag.
        len: Tick,
        /// The shortest a note becomes: the grid cell at the grabbed note's start.
        least: Tick,
        /// Where the drag began, across.
        origin: f32,
        /// The change of length the pointer asks for now.
        dlen: Tick,
    },
    /// A Paint drag: the cells placed so far run from `lo` to `hi` steps of `step` from `origin`.
    Paint {
        /// The gesture: every cell of the stroke carries it.
        id: GestureId,
        /// The first note's start.
        origin: Tick,
        /// The distance between notes.
        step: Tick,
        /// The earliest step placed.
        lo: i64,
        /// The latest step placed.
        hi: i64,
    },
    /// A Select, Delete or Mute drag: the box from `origin`, and the notes a Delete or Mute drag already took.
    Sweep {
        /// Where the press began.
        origin: Pos2,
        /// Where the pointer is.
        now: Pos2,
        /// The notes the drag already erased or muted.
        crossed: Vec<u64>,
    },
    /// A Slice press: a cut from the row pressed at `origin` to the pointer's, made on the release.
    Slice {
        /// Where the press began.
        origin: Pos2,
        /// Where the pointer is.
        now: Pos2,
    },
    /// A lane press editing one note's level.
    Level {
        /// The gesture.
        id: GestureId,
        /// The note.
        note: u64,
        /// Its level before the press.
        before: f32,
    },
}

/// What part a press is on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pressed {
    /// The grid.
    Grid,
    /// The note at this index of `notes`.
    Note(usize),
}

/// The pass's reports, gathered by `update` and `paint` for `finish`.
#[derive(Default)]
struct Events {
    edit: Option<EditEvent<NoteEdit>>,
    place: Vec<(Tick, u8, GestureId)>,
    select: Option<SelectionChange<u64>>,
    open: Option<u64>,
    erase: Vec<u64>,
    mute: Option<u64>,
    slice: Option<(Vec<u64>, Tick)>,
    ghost: Option<u64>,
    level: Option<EditEvent<(u64, f32)>>,
    audition: Option<Option<(u8, Option<u64>)>>,
    context: Option<(Option<u64>, Pos2)>,
    activate: Option<(Tick, u8)>,
    key_height: Option<f32>,
    release_keyboard: bool,
    ruler: Option<TimelineRulerResponse>,
    lane_corner: Option<ButtonOutput>,
}

/// What the gutter leaves the roll once `paint` has shown it: the keys it covers and their names, which the access
/// names and the rows still read.
struct ShownKeys {
    range: RangeInclusive<u8>,
    names: Vec<(u8, String)>,
}

/// Pitched rows on the view's `TimeAxis` holding notes and ghosts, with the keys beside them, an optional level lane
/// and one Tab stop. Each note in view is a part with automation key `<key>.note<n>`, `n` its index in `notes`.
#[must_use = "show the roll"]
#[derive(Component, Props)]
pub struct PianoRoll<'a> {
    #[common]
    common: Common,
    notes: &'a [PianoNote],
    top_key: Bind<'a, f32>,
    /// The notes of other clips, drawn behind the roll's own.
    #[prop]
    ghosts: &'a [PianoNote],
    /// Whether a press on a ghost reports it.
    #[prop]
    ghosts_pickable: bool,
    /// The ids of the selected notes.
    #[prop]
    selection: &'a [u64],
    /// The tool a press on the grid uses.
    #[prop]
    tool: NoteTool,
    /// Pointer for the tool over empty pitch rows. Notes and resize handles keep their own cursors.
    #[prop(into)]
    grid_cursor: craft_behavior::Cursor,
    /// Who runs the cell cursor's editing keys.
    #[prop]
    edit_keys: EditKeys,
    /// Arrow combinations the visible cursor takes with [`EditKeys::Commands`].
    /// By default it takes every combination without Alt. Hosts can reserve
    /// additional modified arrows for their own editing commands.
    #[prop]
    cursor_mods: NudgeMods,
    /// A row's height, held to the key row's zoom range (`size.plot.key_row_least` to `key_row_most`); the default is
    /// `size.plot.key_row`.
    #[prop]
    key_height: f32,
    /// Fit every key in the gutter's range to the grid, even below the ordinary minimum row height.
    /// The bound top key and `key_height` keep their free-scroll values. On a vertical wheel,
    /// row zoom or a cursor move beyond the range, resume free scrolling over all MIDI keys when
    /// [`PianoRollOutput::release_keyboard`] is set.
    #[prop]
    fit_keyboard: bool,
    /// The grid has equal snap cells starting at zero. Count columns directly even when
    /// the view is far past the last note. Leave this off for changing cell lengths.
    #[prop]
    uniform_cells: bool,
    /// The keys of the scale, from C, shaded in the rows.
    #[prop]
    scale: Option<[bool; 12]>,
    /// With a scale, tint its rows and keys over the usual pitch bands, marking this pitch class
    /// (C is zero) more strongly on the grid. Without a root the scale sets the bands alone.
    #[prop]
    scale_root: Option<u8>,
    /// The time range the roll covers.
    #[prop]
    range: Option<TimeRange>,
    /// A selected span of time on the pitch rows. Unlike the roll's range, it does not constrain edits.
    #[prop]
    time_selection: Option<TimeRange>,
    /// The targets a time snaps to.
    #[prop]
    snap: Option<&'a SnapTargets>,
    /// The lower level lane.
    #[prop]
    levels: Option<NoteLevels>,
    /// The keyboard cursor: a time and a key.
    #[prop]
    cursor: Option<Bind<'a, (Tick, u8)>>,
    /// Where a Shift move of the cursor started.
    #[prop]
    cursor_anchor: Option<Bind<'a, Option<(Tick, u8)>>>,
    /// The channel colour for notes, resize previews and lane stems. Defaults to the theme accent.
    #[prop(into)]
    note_color: Option<DataColor>,
    /// Groups 1 and up override the channel colour on notes, resize previews and lane stems.
    /// Each entry pairs a swatch with the host's spoken group name, appended to the note's access name.
    /// Background ghosts keep their own look.
    #[prop]
    color_groups: &'a [(DataColor, String)],
    /// Whether a note's fill runs from dim to full with its velocity, or its level if velocity is absent.
    #[prop]
    shade_by_level: bool,
    /// The key gutter beside the rows.
    #[prop]
    keys: Option<PianoKeys<'a>>,
    /// The ruler over the grid's columns, laid from the grid's left edge so its ticks and the grid's lines align.
    #[prop]
    ruler: Option<TimelineRuler<'a>>,
    /// The host's button in the lane's corner under the gutter, shown with `levels`.
    #[prop]
    lane_corner: Option<Button<'a>>,
    /// Keys to bring into view this pass: centred in the rows, or from the top when taller than the view. The host
    /// passes it once.
    #[prop]
    show_keys: Option<RangeInclusive<u8>>,
    places: Option<&'a dyn Fn(Tick, Tick) -> String>,
    /// The pass's reports.
    out: Events,
    /// The gutter's width this pass, from its own measure.
    gutter_width: f32,
    /// The ruler's height this pass, from its own measure.
    ruler_height: f32,
    /// The gutter's range and names once `paint` has shown it.
    shown_keys: Option<ShownKeys>,
    /// The gutter's press this pass.
    gutter_edges: Vec<KeyEdge>,
    /// The top key as `update` read and wrote it this pass.
    top: Option<f32>,
    /// The Select tool's box this pass: where it began and where the pointer is.
    band: Option<(Pos2, Pos2)>,
    /// The running resize this pass, which `paint` previews: the notes it holds, the change of length and the shortest.
    resizing: Option<(Vec<u64>, Tick, Tick)>,
    /// The held slice this pass, which `paint` draws as its cut line: where it began and where the pointer is.
    slicing: Option<(Pos2, Pos2)>,
    /// Whether the keyboard cursor shows this pass (focus shown by keyboard use), as `update` read it.
    cursor_shown: bool,
}

impl<'a> PianoRoll<'a> {
    /// A roll named `label` of `notes`, scrolled to `top_key`.
    pub fn new(label: impl Into<Label>, notes: &'a [PianoNote], top_key: Bind<'a, f32>) -> Self {
        Self {
            common: Common::new(),
            notes,
            top_key,
            ghosts: &[],
            ghosts_pickable: false,
            selection: &[],
            tool: NoteTool::Draw,
            grid_cursor: CursorIcon::Crosshair.into(),
            edit_keys: EditKeys::Own,
            cursor_mods: NO_ALT,
            key_height: f32::NAN,
            fit_keyboard: false,
            uniform_cells: false,
            scale: None,
            scale_root: None,
            range: None,
            time_selection: None,
            snap: None,
            levels: None,
            cursor: None,
            cursor_anchor: None,
            note_color: None,
            color_groups: &[],
            shade_by_level: false,
            keys: None,
            ruler: None,
            lane_corner: None,
            show_keys: None,
            places: None,
            out: Events::default(),
            gutter_width: 0.0,
            ruler_height: 0.0,
            shown_keys: None,
            gutter_edges: Vec::new(),
            top: None,
            band: None,
            resizing: None,
            slicing: None,
            cursor_shown: false,
        }
        .label(label)
        .ltr_axis()
    }

    /// Words a start and a length for a note's access name and the grid's value: the host's spoken place.
    pub fn places(mut self, place: &'a dyn Fn(Tick, Tick) -> String) -> Self {
        self.places = Some(place);
        self
    }

    /// Hands the gutter the rows this pass places keys with, so its keys stand level with the notes.
    fn feed_gutter(&mut self, grid: Rows) {
        let rows = PitchRows {
            top_key: grid.top_key,
            key_height: grid.height,
            fitted: grid.fitted,
            keys: self.key_range(),
            scale: self.scale.filter(|_| self.scale_root.is_some()),
        };
        self.keys = self.keys.take().map(|keys| keys.rows(rows));
    }

    /// The keys the rows cover: the gutter's, else every MIDI key.
    fn key_range(&self) -> RangeInclusive<u8> {
        let range = match (&self.keys, &self.shown_keys) {
            (Some(keys), _) => keys.range(),
            (None, Some(shown)) => shown.range.clone(),
            (None, None) => 0..=127,
        };
        if range.is_empty() { 0..=127 } else { range }
    }

    /// `key`'s name as the gutter gives it, else its note name.
    fn key_name(&self, key: u8) -> String {
        if let Some(keys) = &self.keys {
            return keys.name_of(key);
        }
        self.shown_keys
            .as_ref()
            .and_then(|shown| shown.names.iter().find(|(named, _)| *named == key).map(|(_, name)| name.clone()))
            .unwrap_or_else(|| note_name(key))
    }

    /// `key`'s name, a comma and the host's place of `start` and `len`; the name alone without `places`.
    fn spoken(&self, key: u8, start: Tick, len: Tick) -> String {
        let name = self.key_name(key);
        match self.places {
            Some(place) => format!("{name}, {}", place(start, len)),
            None => name,
        }
    }

    /// The top key shown this pass.
    fn shown_top(&self) -> f32 {
        self.top.or_else(|| self.top_key.value().copied()).unwrap_or_else(|| f32::from(*self.key_range().end()))
    }

    /// A row's height: the prop held to the key row's zoom range (`size.plot.key_row_least` to `key_row_most`), or with
    /// none given `size.plot.key_row`, which the range holds only once an app changed it.
    fn row_height(&self, style: &PianoRollStyle) -> f32 {
        if !self.key_height.is_nan() {
            return within(self.key_height, style.row_least, style.row_most);
        }
        if (style.row_least, style.row_most) == style.own_limits {
            style.row_height
        } else {
            within(style.row_height, style.row_least, style.row_most)
        }
    }

    /// The ordinary rows, also used when leaving a temporarily fitted range.
    fn free_rows(&self, style: &PianoRollStyle) -> Rows {
        let range = if self.fit_keyboard { 0..=127 } else { self.key_range() };
        Rows { top: 0.0, top_key: self.shown_top(), height: self.row_height(style), lo: *range.start(), hi: *range.end(), fitted: false }
    }

    fn layout(&self, rect: Rect, style: &PianoRollStyle) -> Layout {
        let lane_height = if self.levels.is_some() { style.lane.min(rect.height()) } else { 0.0 };
        let rows_bottom = rect.bottom() - lane_height;
        let split = (rect.left() + self.gutter_width).min(rect.right());
        let rows_top = (rect.top() + self.ruler_height).min(rows_bottom);
        let ruler = Rect::from_min_max(pos2(split, rect.top()), pos2(rect.right(), rows_top));
        let gutter = Rect::from_min_max(pos2(rect.left(), rows_top), pos2(split, rows_bottom));
        let grid = Rect::from_min_max(pos2(split, rows_top), pos2(rect.right(), rows_bottom));
        let lane = self.levels.as_ref().map(|_| Rect::from_min_max(pos2(split, rows_bottom), pos2(rect.right(), rect.bottom())));
        let corner = self.levels.as_ref().map(|_| Rect::from_min_max(pos2(rect.left(), rows_bottom), pos2(split, rect.bottom())));
        let rows = if self.fit_keyboard {
            let range = self.key_range();
            let (lo, hi) = (*range.start(), *range.end());
            let height = grid.height().max(f32::EPSILON) / (f32::from(hi - lo) + 1.0);
            Rows { top: grid.top(), top_key: f32::from(hi), height, lo, hi, fitted: true }
        } else {
            Rows { top: grid.top(), ..self.free_rows(style) }
        };
        Layout { ruler, gutter, grid, lane, corner, rows }
    }

    /// Centre a requested range, or start at its highest key if it does not fit. A restored scroll
    /// position can also leave empty rows below the lowest key after a resize or zoom.
    fn requested_top(&self, layout: &Layout) -> Option<f32> {
        if self.fit_keyboard {
            return None;
        }
        let rows = layout.rows;
        let Some(wanted) = &self.show_keys else {
            let top = rows.clamp_top(rows.top_key, layout.grid.height());
            return (top != rows.top_key).then_some(top);
        };
        let (lo, hi) = ((*wanted.start()).max(rows.lo), (*wanted.end()).min(rows.hi));
        if lo > hi {
            return None;
        }
        let view = layout.grid.height();
        let (count, visible) = (f32::from(hi - lo) + 1.0, rows.visible(view));
        let top = if count > visible { f32::from(hi) } else { f32::from(hi) + ((visible - count) / 2.0).floor() };
        Some(rows.clamp_top(top, view))
    }

    /// The notes under the cursor at `at`.
    fn under(&self, at: (Tick, u8)) -> Vec<u64> {
        self.notes.iter().filter(|note| note.holds(at.0, at.1)).map(|note| note.id).collect()
    }

    /// The notes a key acts on: the selection, else the notes under the cursor.
    fn group(&self, at: (Tick, u8)) -> Vec<u64> {
        if self.selection.is_empty() { self.under(at) } else { self.selection.to_vec() }
    }

    /// The notes in the box from the cell at `from` to the cell at `to`: the keys between them, and the time from the
    /// earlier start to the end of the later cell.
    fn boxed(&self, from: (Tick, u8), to: (Tick, u8), divisions: &dyn TimeDivisions) -> Vec<u64> {
        let keys = from.1.min(to.1)..=from.1.max(to.1);
        let first = from.0.min(to.0);
        let last = divisions.cell_at(from.0.max(to.0)).end();
        self.notes.iter().filter(|note| keys.contains(&note.key) && note.start < last && note.start + note.len > first).map(|note| note.id).collect()
    }

    /// `t` snapped to the host's targets within reach, skipping the ends of the notes `except`.
    fn snapped(&self, t: Tick, axis: &TimeAxis, reach: f32, except: &[ClipId]) -> Tick {
        self.snap.map_or(t, |targets| snap_time_except(targets, t, &axis.view, reach, except).0)
    }

    /// `t` floored to its grid cell, for a placement.
    fn floored(&self, t: Tick) -> Tick {
        self.snap.map_or(t, |targets| snap_floor(targets, t))
    }

    /// Whether a press on `pressed` sounds a key: a note with the note tools, the grid with the tools that draw.
    fn sounds(&self, pressed: Pressed) -> bool {
        match pressed {
            Pressed::Note(_) => self.tool.handles_notes(),
            Pressed::Grid => matches!(self.tool, NoteTool::Draw | NoteTool::Paint),
        }
    }

    /// The topmost note under `pos`.
    fn note_at(&self, pos: Pos2, axis: &TimeAxis, layout: &Layout) -> Option<&PianoNote> {
        self.notes.iter().rev().find(|note| layout.shown(note, axis).is_some_and(|rect| rect.contains(pos)))
    }

    /// Turns the pass's press on the grid or a note into the tool's reports. Press phases come once per press
    /// (`PressPhase::Down` on the first pass that reports it), so a pass the frame runs again sees no second Down.
    fn press(&mut self, cx: &mut Cx<'_, Self>, pressed: Pressed, press: PressState, seen: &Seen) {
        let Some(start) = press.phase.start().filter(|start| start.button == PointerButton::Primary) else { return };
        let origin = start.origin;
        let (axis, layout) = (&seen.axis, &seen.layout);
        let left = layout.grid.left();
        let note = match pressed {
            Pressed::Note(index) => self.notes.get(index).cloned(),
            Pressed::Grid => None,
        };
        match press.phase {
            PressPhase::Down { .. } => {
                let t = axis.tick_at(origin.x, left);
                match (&note, self.tool) {
                    (Some(note), tool) if tool.handles_notes() => {
                        if press.mods.shift {
                            self.out.select = Some(SelectionChange::Toggle(note.id));
                        } else if !self.selection.contains(&note.id) {
                            self.out.select = Some(SelectionChange::Set(vec![note.id]));
                        }
                        // The second press of a double click opens it; only its Down knows it is one.
                        if press.double_pressed() {
                            self.out.open = Some(note.id);
                        }
                    }
                    // The cut is made on the release (`sliced`): a click cuts the note under it, a drag the rows it spans.
                    (None, NoteTool::Slice) => *cx.press_slot::<Hold>() = Some(Hold::Slice { origin, now: origin }),
                    (None, NoteTool::Draw | NoteTool::Paint) => {
                        let key = layout.rows.key_at(origin.y);
                        let at = self.floored(t);
                        if self.range.is_none_or(|range| range.contains(at)) {
                            let id = next_gesture_id(&cx.response.ctx);
                            self.out.place.push((at, key, id));
                            if self.tool == NoteTool::Paint {
                                let step = time_divisions(&cx.env).map_or(axis.frame(), |divisions| divisions.cell_at(at).duration).max(Tick(1));
                                *cx.press_slot::<Hold>() = Some(Hold::Paint { id, origin: at, step, lo: 0, hi: 0 });
                            }
                        }
                    }
                    (None, tool @ (NoteTool::Delete | NoteTool::Mute)) => {
                        let under = self.note_at(origin, axis, layout).map(|note| note.id);
                        match (tool, under) {
                            (NoteTool::Delete, Some(id)) => self.out.erase.push(id),
                            (_, Some(id)) => self.out.mute = Some(id),
                            _ => {}
                        }
                        *cx.press_slot::<Hold>() = Some(Hold::Sweep { origin, now: origin, crossed: under.into_iter().collect() });
                    }
                    _ => {}
                }
                if self.sounds(pressed) {
                    let key = note.as_ref().map_or_else(|| layout.rows.key_at(origin.y), |note| note.key);
                    self.out.audition = Some(Some((key, note.as_ref().map(|note| note.id))));
                }
            }
            PressPhase::DragStart { pos, .. } => {
                let running = cx.press_slot::<Hold>().clone().unwrap_or_default();
                match (&note, running) {
                    (Some(note), Hold::Idle) if self.tool.handles_notes() => self.grab(cx, note, origin, seen),
                    (None, Hold::Idle) if self.tool == NoteTool::Select => {
                        *cx.press_slot::<Hold>() = Some(Hold::Sweep { origin, now: pos, crossed: Vec::new() });
                        self.dragged(cx, pos, seen);
                    }
                    _ => self.dragged(cx, pos, seen),
                }
            }
            PressPhase::Drag { pos, .. } => self.dragged(cx, pos, seen),
            PressPhase::Release { pos, click, .. } => {
                let held = cx.press_slot::<Hold>().take().unwrap_or_default();
                match held {
                    Hold::Move { id, grab, .. } if !click => {
                        let after = self.moved(&grab, pos, seen);
                        self.out.edit = Some(EditEvent::commit(id, Mixed::Same(grab.before()), after));
                    }
                    Hold::Resize { id, notes, note, start, len, least, origin, .. } if !click => {
                        // A release back within reach of where the drag began changes nothing: a drag that only went up
                        // or down leaves an off-grid length alone.
                        let dlen = if (pos.x - origin).abs() <= seen.reach { Tick::ZERO } else { self.resized(note, start, len, least, pos, seen) };
                        let before = NoteEdit::Resize { note, notes: notes.clone(), dlen: Tick::ZERO, least };
                        self.out.edit = Some(EditEvent::commit(id, Mixed::Same(before), NoteEdit::Resize { note, notes, dlen, least }));
                    }
                    Hold::Slice { .. } | Hold::Idle if self.tool == NoteTool::Slice => self.out.slice = self.sliced(origin, pos, click, seen),
                    _ => {}
                }
                // A click moves nothing: only a drag reports an edit.
                if click {
                    match (&note, self.tool) {
                        (Some(note), tool) if tool.handles_notes() && press.mods.alt => self.out.open = Some(note.id),
                        (None, NoteTool::Select) => self.out.select = Some(SelectionChange::Clear),
                        _ => {}
                    }
                }
                if self.sounds(pressed) {
                    self.out.audition = Some(None);
                }
            }
            PressPhase::Cancel { reason, .. } => {
                self.cancel(cx, reason);
                if self.sounds(pressed) {
                    self.out.audition = Some(None);
                }
            }
            _ => {}
        }
    }

    /// Begins the drag of `note`: its end zone resizes it, its body moves it with the selection it is in.
    fn grab(&mut self, cx: &mut Cx<'_, Self>, note: &PianoNote, origin: Pos2, seen: &Seen) {
        let row: Vec<(ClipId, TimeRange)> =
            self.notes.iter().filter(|other| other.key == note.key).map(|other| (ClipId(other.id), other.span())).collect();
        let id = next_gesture_id(&cx.response.ctx);
        let label: Arc<str> = Arc::from(cx.resolved.label.to_owned());
        let hit = edge_at(&row, &seen.axis.view, seen.layout.grid.left(), origin.x, &seen.zones);
        let notes = if self.selection.contains(&note.id) { self.selection.to_vec() } else { vec![note.id] };
        if hit.is_some_and(|hit| hit.clip == ClipId(note.id) && hit.edge == ClipEdge::Out) {
            let least = least_len(cx, note.start);
            let before = NoteEdit::Resize { note: note.id, notes: notes.clone(), dlen: Tick::ZERO, least };
            let (start, len) = (note.start, note.len);
            *cx.press_slot::<Hold>() = Some(Hold::Resize { id, notes, note: note.id, start, len, least, origin: origin.x, dlen: Tick::ZERO });
            self.out.edit = Some(EditEvent::begin(id, Mixed::Same(before), label, None));
            return;
        }
        let grab = Grab { notes, note: note.id, start: note.start, key: note.key, origin };
        self.out.edit = Some(EditEvent::begin(id, Mixed::Same(grab.before()), label, None));
        *cx.press_slot::<Hold>() = Some(Hold::Move { id, grab, sounding: note.key });
    }

    /// One pass of the running drag with the pointer at `pos`.
    fn dragged(&mut self, cx: &mut Cx<'_, Self>, pos: Pos2, seen: &Seen) {
        let Some(held) = cx.press_slot::<Hold>().clone() else { return };
        let (axis, layout) = (&seen.axis, &seen.layout);
        match held {
            Hold::Move { id, grab, sounding } => {
                let value = self.moved(&grab, pos, seen);
                if let NoteEdit::Move { dkey, .. } = &value {
                    let now = (i16::from(grab.key) + dkey).clamp(0, 127) as u8;
                    if now != sounding {
                        self.out.audition = Some(Some((now, Some(grab.note))));
                        if let Some(Hold::Move { sounding, .. }) = cx.press_slot::<Hold>().as_mut() {
                            *sounding = now;
                        }
                    }
                }
                self.out.edit = Some(EditEvent::update(id, value));
            }
            Hold::Resize { id, notes, note, start, len, least, .. } => {
                let now = self.resized(note, start, len, least, pos, seen);
                if let Some(Hold::Resize { dlen, .. }) = cx.press_slot::<Hold>().as_mut() {
                    *dlen = now;
                }
                self.out.edit = Some(EditEvent::update(id, NoteEdit::Resize { note, notes, dlen: now, least }));
            }
            Hold::Paint { id, origin, step, lo, hi } => {
                // At most `PAINT_BURST` cells a pass, in sweep order; the next pass goes on from the last one placed.
                let reached = (axis.tick_at(pos.x, layout.grid.left()) - origin).0.div_euclid(step.0);
                let cells: Vec<i64> = if reached > hi {
                    (hi + 1..=reached).take(PAINT_BURST).collect()
                } else if reached < lo {
                    (reached..lo).rev().take(PAINT_BURST).collect()
                } else {
                    return;
                };
                if let Some(Hold::Paint { lo, hi, .. }) = cx.press_slot::<Hold>().as_mut() {
                    for at in &cells {
                        (*lo, *hi) = ((*lo).min(*at), (*hi).max(*at));
                    }
                }
                let key = layout.rows.key_at(pos.y);
                let before = self.out.place.len();
                for at in cells {
                    let start = origin + step * at;
                    if start >= Tick::ZERO && self.range.is_none_or(|range| range.contains(start)) {
                        self.out.place.push((start, key, id));
                    }
                }
                if self.out.place.len() > before {
                    self.out.audition = Some(Some((key, None)));
                }
            }
            Hold::Sweep { origin, crossed, .. } => {
                if let Some(Hold::Sweep { now, .. }) = cx.press_slot::<Hold>().as_mut() {
                    *now = pos;
                }
                match self.tool {
                    NoteTool::Select => {
                        self.band = Some((origin, pos));
                        let band = Rect::from_two_pos(origin, pos);
                        let picked = self
                            .notes
                            .iter()
                            .filter(|note| layout.shown(note, axis).is_some_and(|rect| rect.intersects(band)))
                            .map(|note| note.id)
                            .collect();
                        self.out.select = Some(SelectionChange::Set(picked));
                    }
                    NoteTool::Delete | NoteTool::Mute => {
                        let Some(id) = self.note_at(pos, axis, layout).map(|note| note.id).filter(|id| !crossed.contains(id)) else { return };
                        if self.tool == NoteTool::Delete {
                            self.out.erase.push(id);
                        } else {
                            self.out.mute = Some(id);
                        }
                        if let Some(Hold::Sweep { crossed, .. }) = cx.press_slot::<Hold>().as_mut() {
                            crossed.push(id);
                        }
                    }
                    _ => {}
                }
            }
            Hold::Slice { .. } => {
                if let Some(Hold::Slice { now, .. }) = cx.press_slot::<Hold>().as_mut() {
                    *now = pos;
                }
            }
            Hold::Idle | Hold::Level { .. } => {}
        }
    }

    /// The cut a Slice press from `origin` released at `to` makes, if any: a click cuts the note under it (on the grid
    /// when that falls inside the note, where the pointer is otherwise); a drag cuts the notes `cut` finds.
    fn sliced(&self, origin: Pos2, to: Pos2, click: bool, seen: &Seen) -> Option<(Vec<u64>, Tick)> {
        if click {
            let note = self.note_at(origin, &seen.axis, &seen.layout)?;
            let t = seen.axis.tick_at(origin.x, seen.layout.grid.left());
            let snapped = self.snapped(t, &seen.axis, seen.reach, &[]);
            return Some((vec![note.id], if cuts(note, snapped) { snapped } else { t }));
        }
        let (at, notes) = self.cut(origin, to, seen);
        (!notes.is_empty()).then_some((notes, at))
    }

    /// Where a slice drawn from `from` to `to` cuts and the notes it cuts: those of every key between the two rows whose
    /// row shows in the grid, that the time falls inside. The time is `to`'s, on the grid when that falls inside one of
    /// those notes.
    fn cut(&self, from: Pos2, to: Pos2, seen: &Seen) -> (Tick, Vec<u64>) {
        let (rows, grid) = (seen.layout.rows, seen.layout.grid);
        let (a, b) = (rows.key_at(from.y), rows.key_at(to.y));
        let keys = a.min(b)..=a.max(b);
        let shows = |key: u8| rows.y_of(key) < grid.bottom() && rows.y_of(key) + rows.height > grid.top();
        let crossed: Vec<&PianoNote> = self.notes.iter().filter(|note| keys.contains(&note.key) && shows(note.key)).collect();
        let t = seen.axis.tick_at(to.x, grid.left());
        let snapped = self.snapped(t, &seen.axis, seen.reach, &[]);
        let at = if crossed.iter().any(|note| cuts(note, snapped)) { snapped } else { t };
        (at, crossed.into_iter().filter(|note| cuts(note, at)).map(|note| note.id).collect())
    }

    /// Ends the running gesture without a commit: Escape and the other cancels restore the notes as they were.
    fn cancel(&mut self, cx: &mut Cx<'_, Self>, reason: PressCancel) {
        match cx.press_slot::<Hold>().take() {
            Some(Hold::Move { id, grab, .. }) => {
                self.out.edit = Some(EditEvent::cancel(id, reason.into(), Some(Mixed::Same(grab.before()))));
            }
            Some(Hold::Resize { id, note, notes, least, .. }) => {
                let before = NoteEdit::Resize { note, notes, dlen: Tick::ZERO, least };
                self.out.edit = Some(EditEvent::cancel(id, reason.into(), Some(Mixed::Same(before))));
            }
            Some(Hold::Level { id, note, before }) => {
                self.out.level = Some(EditEvent::cancel(id, reason.into(), Some(Mixed::Same((note, before)))));
            }
            _ => {}
        }
    }

    /// The move of a body drag from `origin` to `pos`: the pressed note's start follows the pointer, snapped, and its
    /// key is the row under the pointer.
    fn moved(&self, grab: &Grab, pos: Pos2, seen: &Seen) -> NoteEdit {
        let (axis, layout) = (&seen.axis, &seen.layout);
        let left = layout.grid.left();
        let shift = axis.tick_at(pos.x, left) - axis.tick_at(grab.origin.x, left);
        let except: Vec<ClipId> = grab.notes.iter().chain([&grab.note]).map(|id| ClipId(*id)).collect();
        let at = self.snapped(grab.start + shift, axis, seen.reach, &except);
        NoteEdit::Move { notes: grab.notes.clone(), dt: at - grab.start, dkey: i16::from(layout.rows.key_at(pos.y)) - i16::from(grab.key) }
    }

    /// The change of length an end drag to `pos` gives the note at `start` that was `len` long: its end goes to the
    /// snapped time, and it is at least `least` long.
    fn resized(&self, note: u64, start: Tick, len: Tick, least: Tick, pos: Pos2, seen: &Seen) -> Tick {
        let end = self.snapped(seen.axis.tick_at(pos.x, seen.layout.grid.left()), &seen.axis, seen.reach, &[ClipId(note)]);
        (end - start).max(least) - len
    }

    /// The lane's press: the stem nearest the press picks the note, and the press and its drag set that note's level.
    fn press_lane(&mut self, cx: &mut Cx<'_, Self>, seen: &Seen) {
        let (Some(lane), Some(levels)) = (seen.layout.lane, self.levels.as_ref()) else { return };
        let axis = &seen.axis;
        let Some(result) = cx.part_if_declared(LANE) else { return };
        let press = result.press;
        if press.phase.start().is_none_or(|start| start.button != PointerButton::Primary) {
            return;
        }
        let level = |y: f32| ((lane.bottom() - y) / lane.height()).clamp(0.0, 1.0);
        match press.phase {
            PressPhase::Down { start, .. } => {
                let stems = self.notes.iter().filter_map(|note| {
                    let x = axis.x_of(note.start, lane.left());
                    let distance = (x - start.origin.x).abs();
                    (distance <= seen.reach).then_some((note, distance))
                });
                let Some((nearest, distance)) = stems.clone().min_by(|a, b| a.1.total_cmp(&b.1)) else { return };
                let hit = if levels.prefer_selected_stem {
                    // A chord's stems can round to the same column. Resolve the
                    // note once here, so crossing another handle never retargets a drag.
                    let selected: std::collections::HashSet<_> = self.selection.iter().copied().collect();
                    let height = |note: &PianoNote| (lane.bottom() - lane.height() * note.level.clamp(0.0, 1.0) - start.origin.y).abs();
                    stems
                        .filter(|(_, dx)| *dx <= distance + 0.5)
                        .map(|(note, _)| note)
                        .min_by(|a, b| selected.contains(&b.id).cmp(&selected.contains(&a.id)).then_with(|| height(a).total_cmp(&height(b))))
                        .unwrap_or(nearest)
                } else {
                    nearest
                };
                let (note, before) = (hit.id, hit.level);
                let id = next_gesture_id(&cx.response.ctx);
                *cx.press_slot::<Hold>() = Some(Hold::Level { id, note, before });
                self.out.level = Some(EditEvent::begin(id, Mixed::Same((note, before)), Arc::from(cx.resolved.label.to_owned()), None));
            }
            PressPhase::Held { pos, .. } | PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } => {
                if let Some(Hold::Level { id, note, .. }) = cx.press_slot::<Hold>().clone() {
                    self.out.level = Some(EditEvent::update(id, (note, level(pos.y))));
                }
            }
            PressPhase::Release { pos, .. } => {
                if let Some(Hold::Level { id, note, before }) = cx.press_slot::<Hold>().take() {
                    self.out.level = Some(EditEvent::commit(id, Mixed::Same((note, before)), (note, level(pos.y))));
                }
            }
            PressPhase::Cancel { reason, .. } => self.cancel(cx, reason),
            _ => {}
        }
    }

    /// The vertical wheel scrolls the rows; the zoom share, which `wheel_gate` admits only with the command modifier
    /// and Alt, asks for another row height, which the host stores and passes back. The horizontal wheel and the plain
    /// zoom stay the view's. `take_wheel` gives a pass's wheel once, so a pass the frame runs again scrolls nothing.
    fn wheel(&mut self, cx: &mut Cx<'_, Self>, layout: &Layout, style: &PianoRollStyle) {
        let Some(wheel) = cx.take_wheel() else { return };
        let rows = self.free_rows(style);
        let zooming = wheel.zoom.is_finite() && wheel.zoom > 0.0 && wheel.zoom != 1.0;
        self.out.release_keyboard = self.fit_keyboard && (zooming || wheel.scroll.y != 0.0);
        if zooming {
            let next = within(rows.height * wheel.zoom, style.row_least, style.row_most);
            if next != rows.height {
                self.out.key_height = Some(next);
            }
        }
        if wheel.scroll.y != 0.0 {
            let next = rows.clamp_top(rows.top_key + wheel.scroll.y / rows.height, layout.grid.height());
            self.set_top(cx, next);
        }
    }

    /// Writes `top` to the bound top key.
    fn set_top(&mut self, cx: &mut Cx<'_, Self>, top: f32) {
        let before = self.shown_top();
        if top == before {
            return;
        }
        let event = EditEvent::set(Mixed::Same(before), top, Arc::from(""), None);
        let _ = self.top_key.reborrow().write(cx, &event);
        self.top = Some(top);
    }

    /// The cell cursor's keys under the view's `TimeKeys::Cells`. Intents and claimed chords reach only the focus
    /// owner and only the pass the frame's input enters, so a pass the frame runs again moves nothing. A roll that is
    /// not `editable` still moves the cursor and selects, and reports no edit.
    fn cell_keys(&mut self, cx: &mut Cx<'_, Self>, layout: &Layout, editable: bool) {
        if time_keys(&cx.env) != TimeKeys::Cells {
            return;
        }
        let Some(divisions) = time_divisions(&cx.env) else { return };
        let Some(start) = self.cursor.as_mut().and_then(|cursor| cursor.reborrow().read(cx)).and_then(|held| held.same().copied()) else { return };
        let held_anchor = self.cursor_anchor.as_mut().and_then(|anchor| anchor.reborrow().read(cx)).and_then(|held| held.same().copied()).flatten();
        let mut anchor = held_anchor;
        let mut at = start;
        // The whole key range, top key first: `Up` steps to the entry before, a higher key.
        let pitches = if self.fit_keyboard { 0..=127 } else { self.key_range() };
        let rows: Vec<u8> = pitches.rev().collect();
        let step =
            |from: (Tick, u8), mv: CellMove, times: usize| (0..times).fold(from, |at, _| cell_cursor::step(at.0, at.1, mv, &*divisions, &rows));
        let label: Arc<str> = Arc::from(cx.resolved.label.to_owned());

        while let Some((mv, mods)) = cx.intents().take_move_where(|mv, mods| cell_step(mv, mods).is_some()) {
            let Some((cell, times)) = cell_step(mv, mods) else { continue };
            let to = step(at, cell, times);
            if mods.extend {
                let from = *anchor.get_or_insert(at);
                self.out.select = Some(SelectionChange::Set(self.boxed(from, to, &*divisions)));
            } else if anchor.take().is_some() {
                self.out.select = Some(SelectionChange::Clear);
            }
            at = to;
        }
        // The editing keys are the host's commands under `EditKeys::Commands`.
        if self.edit_keys == EditKeys::Commands {
            self.write_cursor(cx, layout, start, at, held_anchor, anchor);
            return;
        }
        for (chord, cell) in [(ALT_LEFT, CellMove::Prev), (ALT_RIGHT, CellMove::Next), (ALT_UP, CellMove::Up), (ALT_DOWN, CellMove::Down)] {
            if !cx.take_claimed(chord) {
                continue;
            }
            let to = step(at, cell, 1);
            let notes = self.group(at);
            if editable && !notes.is_empty() && to != at {
                let before = NoteEdit::Move { notes: notes.clone(), dt: Tick::ZERO, dkey: 0 };
                let after = NoteEdit::Move { notes, dt: to.0 - at.0, dkey: i16::from(to.1) - i16::from(at.1) };
                self.out.edit = Some(EditEvent::set(Mixed::Same(before), after, label.clone(), None));
            }
            at = to;
        }
        let entered = cx.intents().take(Intent::Activate);
        let inserted = cx.take_claimed(INSERT);
        if entered || inserted {
            let under = self.under(at);
            if under.is_empty() {
                if editable {
                    self.out.activate = Some(at);
                }
            } else {
                self.out.select = Some(SelectionChange::Set(under));
            }
        }
        let forward = cx.intents().take_exact(&Intent::delete(true, Granularity::Unit));
        let back = cx.intents().take_exact(&Intent::delete(false, Granularity::Unit));
        if editable && (forward || back) {
            self.out.erase = self.group(at);
        }
        let plus = cx.take_claimed(PLUS);
        let equals = cx.take_claimed(EQUALS);
        let minus = cx.take_claimed(MINUS);
        if editable && (plus || equals || minus) {
            let cell = divisions.cell_at(at.0).duration;
            let notes = self.group(at);
            let by = if minus { -cell } else { cell };
            let before = NoteEdit::Lengthen { notes: notes.clone(), by: Tick::ZERO };
            self.out.edit = Some(EditEvent::set(Mixed::Same(before), NoteEdit::Lengthen { notes, by }, label, None));
        }
        self.write_cursor(cx, layout, start, at, held_anchor, anchor);
    }

    /// Writes the cursor the keys moved from `start` to `at`, scrolling its row into view, and the anchor.
    fn write_cursor(
        &mut self,
        cx: &mut Cx<'_, Self>,
        layout: &Layout,
        start: (Tick, u8),
        at: (Tick, u8),
        held_anchor: Option<(Tick, u8)>,
        anchor: Option<(Tick, u8)>,
    ) {
        if at != start {
            if let Some(cursor) = self.cursor.as_mut() {
                let _ = cursor.reborrow().write(cx, &EditEvent::set(Mixed::Same(start), at, Arc::from(""), None));
            }
            // In-range moves leave the stored free-scroll position untouched. A step off the
            // end of a fitted keyboard reveals the new pitch at the ordinary row height.
            if !self.fit_keyboard || !self.key_range().contains(&at.1) {
                self.out.release_keyboard |= self.fit_keyboard;
                let rows = if self.fit_keyboard { self.free_rows(cx.style) } else { layout.rows };
                let key = f32::from(at.1);
                let top = rows.top_key.max(key).min(key + rows.visible(layout.grid.height()) - 1.0);
                self.set_top(cx, top);
            }
        }
        if anchor != held_anchor
            && let Some(bind) = self.cursor_anchor.as_mut()
        {
            let _ = bind.reborrow().write(cx, &EditEvent::set(Mixed::Same(held_anchor), anchor, Arc::from(""), None));
        }
    }

    fn paint_pitch_bands(&self, draw: &Draw<'_>, layout: &Layout, style: &PianoRollStyle) {
        let grid = layout.grid;
        let rows = layout.rows;
        for key in rows.key_at(grid.bottom())..=rows.key_at(grid.top()) {
            let y = rows.y_of(key);
            let row = Rect::from_min_max(pos2(grid.left(), y), pos2(grid.right(), y + rows.height)).intersect(grid);
            if !row.is_positive() {
                continue;
            }
            let band = PaintShape::Rect(row, CornerRadius::ZERO);
            let degree = self.scale.map(|scale| scale[usize::from(key % 12)]);
            let shaded = match (degree, self.scale_root) {
                (Some(in_scale), None) => !in_scale,
                _ => is_black(key),
            };
            draw.fill(&band, if shaded { style.shaded } else { style.row });
            if let (Some(true), Some(root)) = (degree, self.scale_root) {
                let opacity = if key % 12 == root % 12 { Opacity::TINT } else { Opacity::WASH };
                draw.faded(opacity, |draw| draw.fill(&band, style.note));
            }
            if key % 12 == 0 {
                draw.stroke(&PaintShape::Path(vec![row.left_bottom(), row.right_bottom()]), StrokeWidth::Hairline, style.divider);
            }
        }
    }

    fn paint_grid(
        &self,
        draw: &Draw<'_>,
        cx: &Cx<'_, Self>,
        axis: &TimeAxis,
        layout: &Layout,
        scope: &StyleCx<'_>,
        ink_for: &impl Fn(&PianoNote) -> Option<StyleColor>,
    ) {
        let grid = layout.grid;
        let rows = layout.rows;
        let square = CornerRadius::ZERO;
        let style = cx.style;
        self.paint_pitch_bands(draw, layout, style);
        // The pitch bands cover the view's background. Draw its divisions over them from the ruler's
        // time origin, after the key gutter, before the range shading and the notes.
        if grid.is_positive()
            && let Some(divisions) = time_divisions(&cx.env)
        {
            for line in divisions.lines(axis.visible, axis.view.points_per_second, style.grid_gap, f32::INFINITY) {
                let x = axis.x_of(line.at, grid.left());
                let edge_bar = style.music_grid && line.level == 0 && x == grid.left();
                if (x > grid.left() || edge_bar) && x < grid.right() {
                    let rule = |draw: &Draw<'_>| draw.rule(RuleKind::Grid, pos2(x, grid.top()), pos2(x, grid.bottom()));
                    match line.level {
                        0 => rule(draw),
                        // On a piano roll the subdivisions are slightly stronger than the beat guides.
                        2 if style.music_grid => draw.faded(Opacity::SECONDARY, rule),
                        _ => draw.faded(Opacity::DERIVED, rule),
                    }
                }
            }
        }
        if let Some(range) = self.range {
            let (start, end) = (axis.x_of(range.start, grid.left()), axis.x_of(range.end(), grid.left()));
            for outside in [
                Rect::from_min_max(grid.min, pos2(start.min(grid.right()), grid.bottom())),
                Rect::from_min_max(pos2(end.max(grid.left()), grid.top()), grid.max),
            ] {
                if outside.is_positive() {
                    draw.fill(&PaintShape::Rect(outside, square), style.scrim);
                }
            }
        }
        // The opaque pitch rows cover the timeline's background. Carry the ruler's
        // selection down from its own origin, past the key gutter and behind the notes.
        if let Some(span) = self.time_selection {
            let start = axis.x_of(span.start, grid.left()).max(grid.left());
            let end = axis.x_of(span.end(), grid.left()).min(grid.right());
            if start < end && grid.is_positive() {
                let band = Rect::from_x_y_ranges(start..=end, grid.y_range());
                draw.faded(Opacity::WASH, |draw| draw.fill(&PaintShape::Rect(band, square), style.note));
            }
        }
        for ghost in self.ghosts {
            if let Some(rect) = layout.shown(ghost, axis) {
                // Leave adjacent background notes distinct without reducing their pickable area.
                let mut body = rect;
                if rect.width() > style.ghost_gap * 2.0 {
                    body.max.x -= style.ghost_gap;
                }
                if rect.height() > style.ghost_gap * 2.0 {
                    body.max.y -= style.ghost_gap;
                }
                draw.faded(style.ghost_opacity, |draw| draw.fill(&PaintShape::Rect(body, square), style.ghost));
            }
        }
        self.paint_notes(draw, axis, layout, style, scope, ink_for);
        if let Some((origin, now)) = self.band {
            let band = PaintShape::Rect(Rect::from_two_pos(origin, now).intersect(grid), square);
            draw.faded(Opacity::TINT, |draw| draw.fill(&band, style.marquee));
            draw.stroke(&band, StrokeWidth::Hairline, style.marquee);
        }
        // A held slice cuts nothing yet: its cut line runs from the pressed row to the pointer, at the time it would cut.
        if let Some((origin, now)) = self.slicing {
            let seen = Seen { axis: *axis, layout: *layout, reach: style.reach, zones: style.zones };
            let x = axis.x_of(self.cut(origin, now, &seen).0, grid.left());
            let (top, bottom) = (origin.y.min(now.y).max(grid.top()), origin.y.max(now.y).min(grid.bottom()));
            if (grid.left()..=grid.right()).contains(&x) && top < bottom {
                draw.stroke(&PaintShape::Path(vec![pos2(x, top), pos2(x, bottom)]), StrokeWidth::Medium, style.cursor);
            }
        }
        if let Some((at, key)) = self.cursor.as_ref().and_then(|cursor| cursor.value().copied())
            && cx.focus_visible()
            && time_keys(&cx.env) == TimeKeys::Cells
            && let Some(divisions) = time_divisions(&cx.env)
        {
            let cell = divisions.cell_at(at);
            let y = rows.y_of(key);
            let ring = Rect::from_min_max(pos2(axis.x_of(cell.start, grid.left()), y), pos2(axis.x_of(cell.end(), grid.left()), y + rows.height));
            let ring = ring.intersect(grid);
            if ring.is_positive() {
                draw.stroke(&PaintShape::Rect(ring, square), StrokeWidth::Medium, style.cursor);
            }
        }
    }

    fn paint_notes(
        &self,
        draw: &Draw<'_>,
        axis: &TimeAxis,
        layout: &Layout,
        style: &PianoRollStyle,
        scope: &StyleCx<'_>,
        ink_for: &impl Fn(&PianoNote) -> Option<StyleColor>,
    ) {
        let square = CornerRadius::ZERO;
        for note in self.notes {
            let Some(rect) = layout.shown(note, axis) else { continue };
            let shape = PaintShape::Rect(rect, square);
            let share = if note.muted {
                style.dim
            } else if self.shade_by_level {
                style.dim + (1.0 - style.dim) * note.velocity.unwrap_or(note.level).clamp(0.0, 1.0)
            } else {
                1.0
            };
            // A channel can be any colour. Composite the shaded face before choosing its text ink,
            // so the same velocity reads alike over pitch bands and time selections.
            let fill = ink_for(note).map(|color| scope.color(over(Rgba::from(color.egui()).faded(share), style.row.egui().into())));
            if let Some(fill) = fill {
                draw.fill(&shape, fill);
            } else {
                draw.faded(share, |draw| draw.fill(&shape, style.note));
            }
            let room = rect.shrink2(Vec2::new(style.name_inset, 0.0));
            if room.width() >= style.name_room.x && room.height() >= style.name_room.y {
                let name = self.key_name(note.key);
                let ink = fill.map_or(style.name_ink, |face| scope.ink_on(DataColor::new(face.egui())));
                let run = TextRun::new(name.as_str()).role(TypeRole::Caption).color(ink).elide();
                draw.clipped(rect, |draw| {
                    draw.text(room, &run);
                });
            }
            if self.selection.contains(&note.id) {
                draw.stroke(&shape, row_edge(draw, self.fit_keyboard, rect, StrokeWidth::Medium), style.selected);
            } else {
                draw.stroke(&shape, row_edge(draw, self.fit_keyboard, rect, StrokeWidth::Hairline), style.outline);
            }
        }
        // A held resize changes no note yet: each note it holds shows its new length see-through over the note, and a
        // note already shorter than the least one never grows from a shortening drag.
        if let Some((held, dlen, least)) = &self.resizing {
            for note in self.notes.iter().filter(|note| held.contains(&note.id)) {
                let resized = PianoNote { len: (note.len + *dlen).max(note.len.min(*least)), ..note.clone() };
                let Some(rect) = layout.shown(&resized, axis) else { continue };
                let shape = PaintShape::Rect(rect, square);
                draw.faded(Opacity::TINT, |draw| draw.fill(&shape, ink_for(note).unwrap_or(style.note)));
                draw.stroke(&shape, row_edge(draw, self.fit_keyboard, rect, StrokeWidth::Medium), style.selected);
            }
        }
    }

    fn paint_lane(
        &self,
        draw: &Draw<'_>,
        axis: &TimeAxis,
        lane: Rect,
        levels: &NoteLevels,
        style: &PianoRollStyle,
        ink_for: &impl Fn(&PianoNote) -> Option<StyleColor>,
    ) {
        draw.fill(&PaintShape::Rect(lane, CornerRadius::ZERO), style.sunken);
        draw.stroke(&PaintShape::Path(vec![lane.left_top(), lane.right_top()]), StrokeWidth::Hairline, style.divider);
        let y_of = |level: f32| lane.bottom() - lane.height() * level.clamp(0.0, 1.0);
        let rest = y_of(if levels.bipolar { 0.5 } else { 0.0 });
        if levels.bipolar {
            draw.stroke(&PaintShape::Path(vec![pos2(lane.left(), rest), pos2(lane.right(), rest)]), StrokeWidth::Hairline, style.divider);
        }
        for note in self.notes {
            // The stem stands at the note's start, where the note's rect begins.
            let x = axis.x_of(note.start, lane.left());
            if !(lane.left()..=lane.right()).contains(&x) {
                continue;
            }
            let head = pos2(x, y_of(note.level));
            let ink = ink_for(note).unwrap_or(style.note);
            let stem = |draw: &Draw<'_>| {
                draw.stroke(&PaintShape::Path(vec![pos2(x, rest), head]), StrokeWidth::Medium, ink);
                draw.fill(&PaintShape::Circle(head, style.stem_radius), ink);
            };
            if note.muted { draw.faded(style.dim, stem) } else { stem(draw) }
        }
    }
}

/// Whether a slice at `at` cuts `note` in two: a note that starts or ends there keeps its length.
fn cuts(note: &PianoNote, at: Tick) -> bool {
    note.start < at && at < note.start + note.len
}

/// The least length an end drag leaves a note at `start`: its grid cell, or one tick without divisions.
fn least_len(cx: &Cx<'_, PianoRoll<'_>>, start: Tick) -> Tick {
    time_divisions(&cx.env).map_or(Tick(1), |divisions| divisions.cell_at(start).duration).max(Tick(1))
}

/// The cursor move and its count an arrow intent asks for: a cell, or with the platform's command modifier (the
/// intent's `lead`) a bar sideways and an octave up and down. On macOS Cmd+arrows arrive as line and document moves.
fn cell_step(mv: NavMove, mods: MoveMods) -> Option<(CellMove, usize)> {
    let octave = if mods.lead { 12 } else { 1 };
    match mv {
        NavMove::Back => Some((if mods.lead { CellMove::PrevMajor } else { CellMove::Prev }, 1)),
        NavMove::Forward => Some((if mods.lead { CellMove::NextMajor } else { CellMove::Next }, 1)),
        NavMove::Up => Some((CellMove::Up, octave)),
        NavMove::Down => Some((CellMove::Down, octave)),
        NavMove::Start if mods.lead && mods.by == Granularity::Line => Some((CellMove::PrevMajor, 1)),
        NavMove::End if mods.lead && mods.by == Granularity::Line => Some((CellMove::NextMajor, 1)),
        NavMove::Start if mods.lead && mods.by == Granularity::Document => Some((CellMove::Up, 12)),
        NavMove::End if mods.lead && mods.by == Granularity::Document => Some((CellMove::Down, 12)),
        _ => None,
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
    /// Resizes the ends of the notes an end drag took hold of: the selection when the grabbed note is in it, else that
    /// note. The roll previews the drag itself and changes no note: the host applies the commit, every note's length
    /// changed by `dlen` and none made shorter than `least`, as one edit. A note already shorter than `least` keeps its
    /// length when `dlen` shortens and grows by `dlen` when it lengthens, as the preview shows it. A release back within
    /// reach of where the drag began commits `dlen` zero; Escape and a lost keyboard cancel.
    Resize {
        /// The id of the note whose end was grabbed.
        note: u64,
        /// The ids of the notes.
        notes: Vec<u64>,
        /// The change of length: the grabbed note's, its end on the snapped time and its length at least `least`.
        dlen: Tick,
        /// The shortest a note becomes, unless it was shorter before: the grid cell at the grabbed note's start.
        least: Tick,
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
    /// The cells a press on the empty grid or a Paint drag placed this pass, in order, at most 64: the time, the key,
    /// and the press's gesture, which every cell of one stroke shares, the first included.
    pub place: Vec<(Tick, u8, GestureId)>,
    /// A change of the selection.
    pub select: Option<SelectionChange<u64>>,
    /// An Alt-click or double click on a note.
    pub open: Option<u64>,
    /// The notes to erase.
    pub erase: Vec<u64>,
    /// The note a mute press hit.
    pub mute: Option<u64>,
    /// The notes a Slice release cuts, and the one time it cuts them at: the note a click lands on, or every note of the
    /// rows a drag spans that shows in the grid and that the time falls inside. Escape reports nothing; neither does a
    /// release that cuts no note.
    pub slice: Option<(Vec<u64>, Tick)>,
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
    /// The row height the Alt zoom wheel asks for, held to the key row's zoom range.
    pub key_height: Option<f32>,
    /// The vertical wheel, row zoom or keyboard cursor asked to leave the fitted keyboard.
    /// Show the full MIDI range without `fit_keyboard` on the next pass.
    pub release_keyboard: bool,
    rows: Rows,
    grid_y: Rangef,
    /// What the ruler over the grid reported, when the roll shows one.
    pub ruler: Option<TimelineRulerResponse>,
    /// What the button in the lane's corner reported, when the roll shows one; the host opens its menu from it.
    pub lane_corner: Option<ButtonOutput>,
}

impl PianoRollOutput {
    /// The visible vertical extent of a pitch in the note grid in screen points. Notes, the
    /// gutter and pointer actions use these same rows, excluding the ruler and level lane.
    pub fn key_row(&self, key: u8) -> Option<Rangef> {
        self.rows.span(key, self.grid_y)
    }

    fn of(response: Response, events: Events, layout: Layout) -> Self {
        let Events {
            edit,
            place,
            select,
            open,
            erase,
            mute,
            slice,
            ghost,
            level,
            audition,
            context,
            activate,
            key_height,
            release_keyboard,
            ruler,
            lane_corner,
        } = events;
        Self {
            rows: layout.rows,
            grid_y: layout.grid.y_range(),
            response,
            edit,
            place,
            select,
            open,
            erase,
            mute,
            slice,
            ghost,
            level,
            audition,
            context,
            activate,
            key_height,
            release_keyboard,
            ruler,
            lane_corner,
        }
    }
}

impl Outcome for PianoRollOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl Component for PianoRoll<'_> {
    const ROLE: Role = Role::GRID;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_moves().with_deletes().with_claims(&CLAIMS);
    type Style = PianoRollStyle;
    type Output = PianoRollOutput;

    fn style(cx: &StyleCx<'_>, _: PianoRollStyleKey) -> PianoRollStyle {
        let tokens = cx.tokens;
        let plot = &tokens.size.plot;
        let grab = tokens.size.hit.grab;
        // Keep the note grid on the same canvas as the arrangement. The lane colour is
        // reserved for track headers there. Pitch bands should sit behind the notes.
        let surface = &tokens.color.surface;
        let music = cx.env::<TimelineLook>() == TimelineLook::Music;
        let quiet = music && cx.contrast() == Contrast::Standard;
        let (row, shaded) =
            if quiet { (surface.canvas, over(surface.sunken.faded(Opacity::DERIVED), surface.canvas)) } else { (surface.lane, surface.sunken) };
        PianoRollStyle {
            metrics: Metrics::new(),
            zones: EdgeZones { edge: grab, roll: 0.0 },
            reach: tokens.size.hit.target,
            row_height: plot.key_row,
            row_least: plot.key_row_least,
            row_most: plot.key_row_most,
            own_limits: (plot.key_row_least, plot.key_row_most),
            // The lane has no content of its own to take a height from.
            lane: plot.lane,
            room: Vec2::new(tokens.size.plot.width, tokens.size.plot.editor),
            grid_gap: tokens.space.gap.inline,
            music_grid: quiet,
            name_room: Vec2::new(cx.text_width(TypeRole::Caption, "C#5"), tokens.typography.caption.size),
            name_inset: tokens.space.gap.tight,
            stem_radius: tokens.size.handle.sm / 2.0,
            dim: Opacity::DISABLED,
            row: cx.color(row),
            shaded: cx.color(shaded),
            sunken: cx.color(tokens.color.surface.sunken),
            divider: cx.color(tokens.color.line.divider),
            scrim: cx.color(tokens.color.surface.scrim),
            ghost: cx.color(if quiet { tokens.color.text.normal } else { tokens.color.overlay.ghost }),
            ghost_opacity: if quiet { Opacity::TINT } else { Opacity::DISABLED },
            ghost_gap: if music { tokens.stroke.thin } else { 0.0 },
            note: cx.color(tokens.color.accent.fill),
            name_ink: cx.color(tokens.color.text.on_accent_fill),
            selected: cx.color(if music { tokens.color.text.normal } else { tokens.color.text.on_picture }),
            outline: cx.color(tokens.color.line.mark),
            marquee: cx.color(tokens.color.overlay.marquee),
            cursor: cx.color(tokens.color.line.focus),
        }
    }

    /// The cursor's keys only while a cursor is bound: without one the roll takes no arrows. With the host running the
    /// editing keys the roll keeps only the cursor's arrows, and the modified ones only while the cursor shows: after a
    /// pointer press the host's chords (Shift+Up's transpose) have them, and a plain arrow shows the cursor again.
    fn keys(&self) -> KeyUse {
        match (self.cursor.is_some(), self.edit_keys) {
            (false, _) => KeyUse::of(Input::Pointer),
            (true, EditKeys::Own) => Self::KEYS,
            (true, EditKeys::Commands) => {
                let mods = if self.cursor_shown { self.cursor_mods } else { NudgeMods::NONE.with(Mods::NONE) };
                KeyUse::of(Input::Pointer).with_moves().with_activate(ActivateKeys::Neither).with_nudge_mods(mods)
            }
        }
    }

    fn fills(&self) -> Option<Axis> {
        Some(Axis::X)
    }

    /// The gutter's own width beside a plot's room, the ruler's height over them and the lane under them; the rows
    /// scroll, so the gutter's height asks for nothing.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        self.feed_gutter(self.free_rows(cx.style));
        let gutter = match cx.with_changes_in(&mut self.keys) {
            Some(keys) => cx.child("keys", keys, Proposal::Ideal),
            None => Vec2::ZERO,
        };
        let ruler = match cx.with_changes_in(&mut self.ruler) {
            Some(ruler) => cx.child("ruler", ruler, Proposal::Ideal).y,
            None => 0.0,
        };
        let lane = if self.levels.is_some() { cx.style.lane } else { 0.0 };
        Vec2::new(gutter.x + cx.style.room.x, ruler + cx.style.room.y + lane)
    }

    fn sense(&self) -> Sense {
        Sense::FOCUS | Sense::WHEEL_Y | Sense::WHEEL_ZOOM
    }

    /// The zoom share is the row height's, taken only with the command modifier and Alt; the plain zoom stays the
    /// view's.
    fn wheel_gate(&self) -> Option<(Mods, Sense)> {
        Some((Mods { alt: true, ..Mods::CMD }, Sense::WHEEL_ZOOM))
    }

    /// The grid, the ghosts a press may pick, each note in view and the lane. A locked ghost declares no part, so a
    /// press over it reaches the note or the grid under it; a note ranks above a ghost and a ghost above the grid.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        self.feed_gutter(self.free_rows(cx.style));
        self.gutter_width = match cx.with_changes_in(&mut self.keys) {
            Some(keys) => cx.child("keys", keys, Proposal::Ideal).x,
            None => 0.0,
        };
        self.ruler_height = match cx.with_changes_in(&mut self.ruler) {
            Some(ruler) => cx.child("ruler", ruler, Proposal::Ideal).y,
            None => 0.0,
        };
        let Some(axis) = time_axis(&cx.env) else { return };
        let mut layout = self.layout(rect, cx.style);
        // Position hit targets and notes together. Update writes the corrected position back to the host.
        if let Some(top) = self.requested_top(&layout) {
            self.top = Some(top);
            layout = self.layout(rect, cx.style);
        }
        if layout.grid.is_positive() {
            cx.part(GRID, layout.grid)
                .sense(Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK | Sense::TAKE_FOCUS)
                .priority(HitPriority::BODY)
                .cursor(self.grid_cursor.clone())
                .pointer_only("the cell cursor places and picks notes from the keyboard");
        }
        if self.ghosts_pickable {
            for (index, ghost) in self.ghosts.iter().enumerate() {
                let Some(area) = layout.shown(ghost, &axis) else { continue };
                let part = cx.part(GHOST.at(index as u64), area);
                let part = if self.fit_keyboard { part.exact_hit() } else { part };
                part.sense(Sense::CLICK)
                    .priority(HitPriority::new(HitLevel::Body, 1))
                    .cursor(CursorIcon::PointingHand)
                    .pointer_only("a ghost is another clip's note, which that clip's roll edits");
            }
        }
        for (index, note) in self.notes.iter().enumerate() {
            let Some(area) = layout.shown(note, &axis) else { continue };
            let part = cx.part(NOTE.at(index as u64), area);
            let part = if self.fit_keyboard { part.exact_hit() } else { part };
            let part = part
                .sense(if self.tool.sweeps() { Sense::CONTEXT_CLICK } else { Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK | Sense::TAKE_FOCUS })
                .priority(HitPriority::new(HitLevel::Body, 2))
                .cursor(if self.tool.sweeps() { CursorIcon::Crosshair } else { CursorIcon::Grab })
                .pointer_only("the cell cursor moves, lengthens and erases notes");
            if self.selection.contains(&note.id) {
                let _ = part.selected();
            }
        }
        if let Some(lane) = layout.lane.filter(|lane| lane.is_positive()) {
            cx.part(LANE, lane)
                .sense(Sense::DRAG | Sense::SETS_ON_PRESS)
                .cursor(CursorIcon::ResizeVertical)
                .pointer_only("a note's level is set from the host's note commands");
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.cursor_shown = cx.focus_visible();
        self.top = self.top_key.reborrow().read(cx).and_then(|held| held.same().copied());
        let Some(axis) = time_axis(&cx.env) else { return };
        let editable = !cx.resolved.read_only;
        let style = cx.style.clone();
        if let Some(top) = self.requested_top(&self.layout(cx.rect, &style)) {
            self.set_top(cx, top);
        }
        let layout = self.layout(cx.rect, &style);
        let seen = Seen { axis, layout, reach: style.reach, zones: style.zones };

        let mut pressed = None;
        for (index, note) in self.notes.iter().enumerate() {
            let part = NOTE.at(index as u64);
            let Some(result) = cx.part_if_declared(part) else { continue };
            let press = result.press;
            if press.phase.is_press() {
                pressed = Some((Pressed::Note(index), press));
            }
            // A key or an access click on a note picks it, as a plain click does.
            if matches!(cx.part_activated(part), Some(FireSource::Key | FireSource::Access)) {
                self.out.select = Some(SelectionChange::Set(vec![note.id]));
            }
            if let Some((point, _)) = cx.part_context_menu(part) {
                self.out.context = Some((Some(note.id), point));
            }
        }
        if let Some(result) = cx.part_if_declared(GRID) {
            let press = result.press;
            if pressed.is_none() && press.phase.is_press() {
                pressed = Some((Pressed::Grid, press));
            }
            if let Some((point, _)) = cx.part_context_menu(GRID) {
                self.out.context = Some((None, point));
            }
        }
        if editable {
            if let Some((part, press)) = pressed {
                self.press(cx, part, press, &seen);
            }
            if self.ghosts_pickable {
                for (index, ghost) in self.ghosts.iter().enumerate() {
                    let Some(result) = cx.part_if_declared(GHOST.at(index as u64)) else { continue };
                    if matches!(result.press.phase, PressPhase::Down { start, .. } if start.button == PointerButton::Primary) {
                        self.out.ghost = Some(ghost.id);
                    }
                }
            }
            self.press_lane(cx, &seen);
        }
        match cx.press_slot::<Hold>().clone() {
            Some(Hold::Resize { notes, dlen, least, .. }) => self.resizing = Some((notes, dlen, least)),
            Some(Hold::Slice { origin, now }) => self.slicing = Some((origin, now)),
            _ => {}
        }
        self.wheel(cx, &layout, &style);
        if self.cursor.is_some() {
            self.cell_keys(cx, &layout, editable);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let layout = self.layout(cx.rect, cx.style);
        let axis = time_axis(&cx.env);
        if let Some(axis) = &axis {
            let draw = ui.draw();
            ui.with_style(cx.resolved.variant, |scope| {
                // Lift a quiet channel colour against the pitch rows once for the whole roll.
                let channel = self.note_color.map(|color| scope.ink_of(color, cx.style.row.egui().into()));
                // A named swatch stays true to the palette. The label's ink is chosen on the final shaded face.
                let ink_for = |note: &PianoNote| note.group(self.color_groups).map(|(color, _)| scope.color(color.0.into())).or(channel);
                self.paint_grid(&draw, cx, axis, &layout, scope, &ink_for);
                if let (Some(lane), Some(levels)) = (layout.lane, self.levels.as_ref()) {
                    self.paint_lane(&draw, axis, lane, levels, cx.style, &ink_for);
                }
            });
        }
        if let Some(ruler) = self.ruler.take()
            && layout.ruler.is_positive()
        {
            self.out.ruler = Some(ui.child("ruler", layout.ruler, ruler));
        }
        if let (Some(button), Some(corner)) = (self.lane_corner.take(), layout.corner)
            && corner.is_positive()
        {
            self.out.lane_corner = Some(ui.child("lane_corner", corner, button));
        }
        // The gutter is shown last, with this pass's rows; the names of the keys the access tree names stay.
        self.feed_gutter(layout.rows);
        if let Some(keys) = self.keys.take() {
            let range = keys.range();
            let mut wanted: Vec<u8> = self.cursor.as_ref().and_then(|cursor| cursor.value().copied()).map(|(_, key)| key).into_iter().collect();
            if let Some(axis) = &axis {
                for note in self.notes.iter().chain(self.ghosts) {
                    if layout.shown(note, axis).is_some() && !wanted.contains(&note.key) {
                        wanted.push(note.key);
                    }
                }
            }
            let names = wanted.into_iter().map(|key| (key, keys.name_of(key))).collect();
            self.shown_keys = Some(ShownKeys { range, names });
            if layout.gutter.is_positive() {
                self.gutter_edges = ui.child("keys", layout.gutter, keys).edges;
            }
        }
    }

    /// Each note in view is named by its key and its place; the pickable ghosts by their key; the lane by its name.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        // The grid's rows are its keys and its columns the cells the cell cursor steps over, from the start to the end of
        // the content: none without a timeline's divisions.
        let columns = time_axis(&cx.env).zip(time_divisions(&cx.env)).map_or(0, |(axis, divisions)| {
            if self.uniform_cells {
                let step = divisions.cell_at(Tick::ZERO).duration.0.max(1) as u64;
                let cells = (axis.end.0.max(0) as u64).div_ceil(step);
                return usize::try_from(cells).unwrap_or(usize::MAX);
            }
            let (mut at, mut cells) = (Tick::ZERO, 0);
            while at < axis.end {
                let cell = divisions.cell_at(at);
                at = (cell.start + cell.duration).max(at + Tick(1));
                cells += 1;
            }
            cells
        });
        access.grid(GridPlace::grid(self.key_range().count(), columns));
        let Some(axis) = time_axis(&cx.env) else { return };
        let layout = self.layout(cx.rect, cx.style);
        for (index, note) in self.notes.iter().enumerate() {
            if layout.shown(note, &axis).is_none() {
                continue;
            }
            let node = access.node(NOTE.at(index as u64), Role::BUTTON);
            let mut name = self.spoken(note.key, note.start, note.len);
            if let Some((_, group)) = note.group(self.color_groups)
                && !group.is_empty()
            {
                name.push_str(", ");
                name.push_str(group);
            }
            node.name = Name::Text(name);
            node.selected = Some(self.selection.contains(&note.id));
            node.automation_key(&format!("note{index}"));
        }
        if self.ghosts_pickable {
            for (index, ghost) in self.ghosts.iter().enumerate() {
                if layout.shown(ghost, &axis).is_none() {
                    continue;
                }
                let node = access.node(GHOST.at(index as u64), Role::BUTTON);
                node.name = Name::Text(self.spoken(ghost.key, ghost.start, ghost.len));
                node.automation_key(&format!("ghost{index}"));
            }
        }
        if let (Some(levels), Some(_)) = (&self.levels, layout.lane) {
            let node = access.node(LANE, Role::GROUP);
            node.name = Name::Text(levels.name.as_str().to_owned());
            node.automation_key("lane");
        }
    }

    /// The cursor's key name and its place, as the grid's read-out.
    fn value_text(&self, _cx: &Cx<'_, Self>) -> Option<String> {
        let (at, key) = *self.cursor.as_ref()?.value()?;
        Some(self.spoken(key, at, Tick::ZERO))
    }

    fn finish(self, cx: Cx<'_, Self>) -> PianoRollOutput {
        let layout = self.layout(cx.rect, cx.style);
        let mut events = self.out;
        // The pass's last gutter edge decides what sounds: a strike auditions its key, a release stops it.
        match self.gutter_edges.last() {
            Some(KeyEdge::Strike { key, .. }) => events.audition = Some(Some((*key, None))),
            Some(KeyEdge::Release { .. }) => events.audition = Some(None),
            _ => {}
        }
        PianoRollOutput::of(cx.response.clone(), events, layout)
    }
}
