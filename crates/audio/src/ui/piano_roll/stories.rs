//! Stories of `PianoRoll`: each tool, the ghosts locked and pickable, the level lanes, the scale rows and the level
//! shading, each inside a `TimelineView` that publishes the axis and four-quarter divisions with the cell keys.

use std::sync::Arc;

use super::{EditKeys, NoteEdit, NoteLevels, NoteTool, PianoNote, PianoRoll, PianoRollOutput};
use crate::ui::piano_keys::PianoKeys;
use craft_behavior::{EditEvent, SelectionChange};
use craft_timeline::ui::{TimeKeys, TimelineRuler, TimelineView};
use craft_timeline::{Division, FrameRate, SnapTargets, TICKS_PER_SECOND, Tick, TimeDivisions, TimeFormat, TimeRange, TimeView};
use craft_ui::buttons::Button;
use craft_ui::contract::CommandSet;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::layout_components::Stack;
use craft_ui::runtime::commands::Commands as _;
use craft_ui::testing::{Drive, Fixture, StoryData, StoryOutput, story};
use egui::{Ui, pos2};

/// A quarter note at 120 beats a minute: the snapping cell.
const BEAT: Tick = Tick(TICKS_PER_SECOND / 2);
/// Four quarters: the bar.
const BAR: Tick = Tick(TICKS_PER_SECOND * 2);
/// The sequence's end, in bars.
const BARS: i64 = 8;
/// Points per second of the shown view: a beat is wide enough to hit.
const POINTS_PER_SECOND: f64 = 80.0;
/// The keys the gutter shows, two octaves from C4.
const LOW: u8 = 48;
const HIGH: u8 = 72;

/// A fixed four-quarter meter: bars at level 0, beats at level 1, a beat the cell.
struct FourFour;

impl TimeDivisions for FourFour {
    fn lines(&self, range: TimeRange, points_per_second: f64, min_gap: f32, _: f32) -> Vec<Division> {
        let step = if BEAT.seconds() * points_per_second >= f64::from(min_gap) { BEAT } else { BAR };
        let (first, last) = (range.start.0.div_euclid(step.0), range.end().0.div_euclid(step.0));
        (first..=last)
            .map(|n| step * n)
            .filter(|at| range.contains(*at))
            .map(|at| Division::new(at, if at.0.rem_euclid(BAR.0) == 0 { 0 } else { 1 }))
            .collect()
    }

    fn cell_at(&self, t: Tick) -> TimeRange {
        TimeRange::new(BEAT * t.0.div_euclid(BEAT.0), BEAT)
    }

    fn major_at(&self, t: Tick) -> TimeRange {
        TimeRange::new(BAR * t.0.div_euclid(BAR.0), BAR)
    }
}

/// `n` beats.
fn beats(n: i64) -> Tick {
    BEAT * n
}

fn format() -> TimeFormat {
    TimeFormat::timecode(FrameRate::FPS_24)
}

/// The spoken place of a note: the beat it starts on, counted from 1, and its length in beats.
fn place(start: Tick, len: Tick) -> String {
    let at = start.0.div_euclid(BEAT.0) + 1;
    if len == Tick::ZERO { format!("beat {at}") } else { format!("beat {at}, {} beats", len.0 as f64 / BEAT.0 as f64) }
}

/// What one story's roll shows and the host keeps: the view, the rows, the notes, the selection, the cursor and the
/// ruler's playhead.
#[derive(Clone, PartialEq)]
struct Doc {
    view: TimeView,
    top: f32,
    notes: Vec<PianoNote>,
    selection: Vec<u64>,
    cursor: (Tick, u8),
    anchor: Option<(Tick, u8)>,
    key_height: f32,
    playhead: Tick,
}

impl Doc {
    /// A phrase over the first two bars: a rising C major arpeggio, a long note and a muted one, at varied levels.
    fn new() -> Self {
        let notes = vec![
            PianoNote::new(1, beats(0), BEAT, 60).level(0.9),
            PianoNote::new(2, beats(1), BEAT, 64).level(0.6),
            PianoNote::new(3, beats(2), BEAT, 67).level(0.75),
            PianoNote::new(4, beats(4), beats(2), 65).level(0.35),
            PianoNote::new(5, beats(6), BEAT, 62).level(0.5).muted(true),
        ];
        Doc {
            view: TimeView::new(Tick::ZERO, POINTS_PER_SECOND),
            top: 69.0,
            notes,
            selection: Vec::new(),
            cursor: (Tick::ZERO, 60),
            anchor: None,
            key_height: f32::MAX,
            playhead: beats(2),
        }
    }

    /// Runs a grid command at the cursor, as a host that runs the roll's editing keys ([`EditKeys::Commands`]) does: on
    /// the selection when there is one, else on the notes that sound at the cursor.
    fn run(&mut self, command: GridCommand) {
        let (at, key) = self.cursor;
        let under: Vec<u64> =
            self.notes.iter().filter(|note| note.key == key && note.start <= at && at < note.start + note.len).map(|note| note.id).collect();
        let held = if self.selection.is_empty() { under.clone() } else { self.selection.clone() };
        let (dt, dkey, by) = match command {
            GridCommand::AddNote if under.is_empty() => {
                let id = self.next_id();
                self.notes.push(PianoNote::new(id, at, BEAT, key));
                return;
            }
            GridCommand::AddNote | GridCommand::SelectNote => {
                self.selection = under;
                return;
            }
            GridCommand::DeleteNotes => {
                self.notes.retain(|note| !held.contains(&note.id));
                return;
            }
            GridCommand::MoveLeft => (-BEAT, 0, Tick::ZERO),
            GridCommand::MoveRight => (BEAT, 0, Tick::ZERO),
            GridCommand::MoveUp => (Tick::ZERO, 1, Tick::ZERO),
            GridCommand::MoveDown => (Tick::ZERO, -1, Tick::ZERO),
            GridCommand::Lengthen => (Tick::ZERO, 0, BEAT),
            GridCommand::Shorten => (Tick::ZERO, 0, -BEAT),
        };
        for note in self.notes.iter_mut().filter(|note| held.contains(&note.id)) {
            note.start = (note.start + dt).max(Tick::ZERO);
            note.key = (i16::from(note.key) + dkey).clamp(0, 127) as u8;
            note.len = (note.len + by).max(BEAT);
        }
    }

    /// A fresh note id.
    fn next_id(&self) -> u64 {
        self.notes.iter().map(|note| note.id).max().map_or(1, |id| id + 1)
    }

    /// Applies what the roll reported, as a host applies it to its clip.
    fn apply(&mut self, out: &PianoRollOutput) {
        for (at, key) in out.place.iter().map(|&(at, key, _)| (at, key)).chain(out.activate) {
            let id = self.next_id();
            self.notes.push(PianoNote::new(id, at, BEAT, key));
        }
        self.notes.retain(|note| !out.erase.contains(&note.id));
        if let Some(id) = out.mute
            && let Some(note) = self.notes.iter_mut().find(|note| note.id == id)
        {
            note.muted = !note.muted;
        }
        if let Some((ids, at)) = &out.slice {
            for id in ids {
                let Some(index) = self.notes.iter().position(|note| note.id == *id && note.start < *at && *at < note.start + note.len) else {
                    continue;
                };
                let next = self.next_id();
                let note = &mut self.notes[index];
                let tail = PianoNote::new(next, *at, note.start + note.len - *at, note.key).level(note.level).muted(note.muted);
                note.len = *at - note.start;
                self.notes.push(tail);
            }
        }
        match &out.select {
            Some(SelectionChange::Set(ids)) => self.selection = ids.clone(),
            Some(SelectionChange::Toggle(id)) => match self.selection.iter().position(|held| held == id) {
                Some(at) => {
                    self.selection.remove(at);
                }
                None => self.selection.push(*id),
            },
            Some(SelectionChange::Clear) => self.selection.clear(),
            _ => {}
        }
        if let Some(EditEvent::Commit { after, .. } | EditEvent::Set { after, .. }) = &out.edit {
            self.edit(after);
        }
        if let Some(EditEvent::Commit { after: (id, level), .. } | EditEvent::Set { after: (id, level), .. }) = &out.level
            && let Some(note) = self.notes.iter_mut().find(|note| note.id == *id)
        {
            note.level = *level;
        }
        if let Some(height) = out.key_height {
            self.key_height = height;
        }
    }

    fn edit(&mut self, edit: &NoteEdit) {
        match edit {
            NoteEdit::Move { notes, dt, dkey } => {
                for note in self.notes.iter_mut().filter(|note| notes.contains(&note.id)) {
                    note.start = (note.start + *dt).max(Tick::ZERO);
                    note.key = (i16::from(note.key) + dkey).clamp(0, 127) as u8;
                }
            }
            NoteEdit::Resize { notes, dlen, least, .. } => {
                for note in self.notes.iter_mut().filter(|note| notes.contains(&note.id)) {
                    note.len = (note.len + *dlen).max(note.len.min(*least));
                }
            }
            NoteEdit::Lengthen { notes, by } => {
                for note in self.notes.iter_mut().filter(|note| notes.contains(&note.id)) {
                    note.len = (note.len + *by).max(BEAT);
                }
            }
        }
    }
}

/// What a story changes about the roll it shows.
#[derive(Clone, Copy, Default)]
struct Look {
    tool: NoteTool,
    /// Another clip's notes behind the roll's, pickable or not.
    ghosts: Option<bool>,
    /// A level lane, bipolar or not.
    levels: Option<bool>,
    /// The C major scale's rows.
    scale: bool,
    /// Fills by level.
    shade: bool,
    /// A ruler over the grid's columns.
    ruler: bool,
    /// A button in the lane's corner under the gutter.
    corner: bool,
    /// Who runs the cursor's editing keys.
    edit_keys: EditKeys,
}

/// The host's grid commands of the story whose roll leaves its editing keys to them, rebindable as any command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "pianoRollStory", scope = "story.pianoRoll", story)]
#[non_exhaustive]
pub enum GridCommand {
    #[command(label = "Add note at cursor", default = "Insert")]
    AddNote,
    #[command(label = "Select note at cursor", default = "Enter")]
    SelectNote,
    #[command(label = "Move notes left", default = "Alt+Left")]
    MoveLeft,
    #[command(label = "Move notes right", default = "Alt+Right")]
    MoveRight,
    #[command(label = "Move notes up", default = "Alt+Up")]
    MoveUp,
    #[command(label = "Move notes down", default = "Alt+Down")]
    MoveDown,
    #[command(label = "Lengthen notes", default = "=")]
    Lengthen,
    #[command(label = "Shorten notes", default = "-")]
    Shorten,
    #[command(label = "Delete notes at cursor", default = "Delete")]
    DeleteNotes,
}

/// The notes of another clip, overlapping the phrase.
fn ghost_notes() -> Vec<PianoNote> {
    vec![PianoNote::new(101, beats(1), beats(2), 62), PianoNote::new(102, beats(3), beats(2), 57), PianoNote::new(103, beats(5), beats(2), 64)]
}

/// The keys of C major, from C.
const C_MAJOR: [bool; 12] = [true, false, true, false, true, true, false, true, false, true, false, true];

/// The roll of the story `name` with `look`, in a time view over eight bars with the cell keys, applying what it reports.
fn shown(ui: &mut Ui, data: &mut StoryData, name: &'static str, look: Look) -> StoryOutput {
    let doc = data.value(name, Doc::new());
    let mut ran = Vec::new();
    let divisions: Arc<dyn TimeDivisions> = Arc::new(FourFour);
    let mut targets = SnapTargets::new();
    targets.grid(Arc::clone(&divisions));
    targets.ranges(doc.notes.iter().map(|note| TimeRange::new(note.start, note.len)));
    let ghosts = if look.ghosts.is_some() { ghost_notes() } else { Vec::new() };
    let Doc { view, top, notes, selection, cursor, anchor, key_height, playhead } = &mut *doc;
    let mut shown = TimelineView::new("Time", Bind::bound(view), format(), BAR * BARS)
        .divisions(Arc::clone(&divisions))
        .time_keys(TimeKeys::Cells)
        .show(ui, |ui, _| {
            let mut roll = |ui: &mut Ui| {
                let roll = PianoRoll::new("Notes", &notes[..], Bind::bound(&mut *top))
                    .tool(look.tool)
                    .edit_keys(look.edit_keys)
                    .selection(&selection[..])
                    .ghosts(&ghosts)
                    .ghosts_pickable(look.ghosts == Some(true))
                    .snap(&targets)
                    .key_height(*key_height)
                    .cursor(Bind::bound(&mut *cursor))
                    .cursor_anchor(Bind::bound(&mut *anchor))
                    .shade_by_level(look.shade)
                    .keys(PianoKeys::new("Keys", LOW..=HIGH))
                    .places(&place);
                let roll = match look.levels {
                    Some(bipolar) => roll.levels(NoteLevels::new(if bipolar { "Pan" } else { "Velocity" }, bipolar)),
                    None => roll,
                };
                let roll = if look.scale { roll.scale(C_MAJOR).scale_root(0) } else { roll };
                let roll = if look.ruler { roll.ruler(TimelineRuler::new("Ruler", Bind::bound(&mut *playhead))) } else { roll };
                let roll = if look.corner { roll.lane_corner(Button::new("Velocity")) } else { roll };
                roll.show(ui)
            };
            if look.edit_keys != EditKeys::Commands {
                return Some(roll(ui));
            }
            // The host's commands run in its scope around the roll, inside the time view's own (whose = and − zoom).
            Stack::new()
                .fill()
                .command_scope(<GridCommand as CommandSet>::SCOPE)
                .show(ui, |ui, cx| {
                    while let Some((command, _)) = cx.take_command::<GridCommand>() {
                        ran.push(command);
                    }
                    roll(ui)
                })
                .inner
        });
    let _ = shown.settle(|_, out| {
        if let Some(out) = out {
            doc.apply(out);
        }
    });
    for command in ran {
        doc.run(command);
    }
    shown.inner.flatten().map(StoryOutput::from).unwrap_or_default()
}

/// Clicks the empty grid in the roll's last quarter, past the gutter: the tool's press there.
fn press_the_grid(fixture: &mut Fixture) {
    let area = fixture.shown();
    fixture.click_at(pos2(area.right() - area.width() / 4.0, area.center().y));
    fixture.idle(2);
}

/// Drags along the empty grid in the roll's second half: the tool's drag there.
fn drag_along_the_grid(fixture: &mut Fixture) {
    let area = fixture.shown();
    fixture.drag_at(pos2(area.center().x, area.center().y), egui::vec2(area.width() / 4.0, 0.0));
    fixture.idle(2);
}

/// A press on the empty grid places a note of one cell, floored to its cell.
#[story(PianoRoll<'static>, covers = [Default], drive = Drive::Custom(press_the_grid), title = "Draw")]
fn piano_roll_draw(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, "draw", Look::default())
}

/// A drag places a note in each cell it crosses.
#[story(PianoRoll<'static>, covers = [], drive = Drive::Custom(drag_along_the_grid), title = "Paint")]
fn piano_roll_paint(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, "paint", Look { tool: NoteTool::Paint, ..Look::default() })
}

/// A drag deletes every note it crosses.
#[story(PianoRoll<'static>, covers = [], drive = Drive::Custom(drag_along_the_grid), title = "Delete")]
fn piano_roll_delete(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, "delete", Look { tool: NoteTool::Delete, ..Look::default() })
}

/// A drag mutes every note it crosses; a muted note fades.
#[story(PianoRoll<'static>, covers = [], drive = Drive::Custom(drag_along_the_grid), title = "Mute")]
fn piano_roll_mute(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, "mute", Look { tool: NoteTool::Mute, ..Look::default() })
}

/// A drag on the empty grid selects the notes its box touches.
#[story(PianoRoll<'static>, covers = [], drive = Drive::Custom(drag_along_the_grid), title = "Select")]
fn piano_roll_select(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, "select", Look { tool: NoteTool::Select, ..Look::default() })
}

/// A click on a note cuts it at the snapped time; a drag up or down cuts every note of the rows it spans at the time it
/// is let go, its cut line following the pointer until then.
#[story(PianoRoll<'static>, covers = [], drive = Drive::Never, title = "Slice")]
fn piano_roll_slice(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, "slice", Look { tool: NoteTool::Slice, ..Look::default() })
}

/// Another clip's notes behind the roll's: a press goes through them to the grid or the note under it.
#[story(PianoRoll<'static>, covers = [], drive = Drive::Never, title = "Ghosts locked")]
fn piano_roll_ghosts_locked(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, "ghosts locked", Look { ghosts: Some(false), ..Look::default() })
}

/// Another clip's notes behind the roll's: a press on one reports it, and a note over it still wins.
#[story(PianoRoll<'static>, covers = [], drive = Drive::Never, title = "Ghosts unlocked")]
fn piano_roll_ghosts_unlocked(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, "ghosts unlocked", Look { ghosts: Some(true), ..Look::default() })
}

/// A lane under the rows with a stem at each note's start, up from the floor.
#[story(PianoRoll<'static>, covers = [], drive = Drive::Never, title = "Levels lane")]
fn piano_roll_levels_lane(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, "levels", Look { levels: Some(false), ..Look::default() })
}

/// A lane whose stems run up and down from a centre line.
#[story(PianoRoll<'static>, covers = [], drive = Drive::Never, title = "Bipolar levels lane")]
fn piano_roll_bipolar_levels_lane(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, "bipolar levels", Look { levels: Some(true), ..Look::default() })
}

/// The rows of the keys outside C major shaded.
#[story(PianoRoll<'static>, covers = [], drive = Drive::Never, title = "Scale rows")]
fn piano_roll_scale_rows(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, "scale", Look { scale: true, ..Look::default() })
}

/// Each note's fill from dim at level 0 to the full fill at 1.
#[story(PianoRoll<'static>, covers = [], drive = Drive::Never, title = "Level shading")]
fn piano_roll_level_shading(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, "level shading", Look { shade: true, ..Look::default() })
}

/// A ruler over the grid's columns: its ticks and the grid's beat lines share one left edge beside the gutter.
#[story(PianoRoll<'static>, covers = [], drive = Drive::Never, title = "Ruler over the grid")]
fn piano_roll_ruler_over_the_grid(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, "ruler", Look { ruler: true, ..Look::default() })
}

/// A button in the level lane's corner under the gutter: the host opens its lane menu from the button's output.
#[story(PianoRoll<'static>, covers = [], drive = Drive::Never, title = "Lane corner")]
fn piano_roll_lane_corner_button(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, "lane corner", Look { levels: Some(false), corner: true, ..Look::default() })
}

/// The cursor's editing keys left to the host's commands (`EditKeys::Commands`): Insert, Enter, Alt+arrows, = and −
/// and Delete run the story's rebindable grid commands at the cursor; the arrows still move the cursor.
#[story(PianoRoll<'static>, covers = [], drive = Drive::Never, title = "Editing keys as host commands")]
fn piano_roll_editing_keys_as_host_commands(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, "host commands", Look { edit_keys: EditKeys::Commands, ..Look::default() })
}
