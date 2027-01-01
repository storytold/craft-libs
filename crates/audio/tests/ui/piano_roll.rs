//! Trials of the piano roll: its gestures on the pitch rows, ghost arbitration, the level lane and the keyboard box
//! select, each through a `TimelineView` that publishes the axis and four-quarter divisions.

use std::cell::RefCell;
use std::ops::RangeInclusive;
use std::rc::Rc;
use std::sync::Arc;

use craft_audio::ui::piano_keys::PianoKeys;
use craft_audio::ui::piano_roll::{EditKeys, NoteEdit, NoteLevels, NoteTool, PianoNote, PianoRoll, PianoRollStyle};
use craft_behavior::{EditEvent, GestureId, GesturePhase, Mixed, PartKey, PartRef, SelectionChange};
use craft_timeline::ui::{TimeKeys, TimelineView};
use craft_timeline::{Division, FrameRate, SnapTargets, TICKS_PER_SECOND, Tick, TimeDivisions, TimeFormat, TimeRange, TimeView};
use craft_ui::contract::CommandSet;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout_components::Stack;
use craft_ui::runtime::commands::Commands as _;
use craft_ui::style::Adjust;
use craft_ui::testing::{Fixture, focus, input, pointer, trial};
use egui::{Event, Id, Key, Modifiers, Pos2, Rect, pos2, vec2};

/// A quarter note at 120 beats a minute: the snapping cell.
const BEAT: Tick = Tick(TICKS_PER_SECOND / 2);
/// Four quarters: the bar.
const BAR: Tick = Tick(TICKS_PER_SECOND * 2);
/// Points per second of the view: a beat is 50 points.
const POINTS_PER_SECOND: f64 = 100.0;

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

/// What the roll is shown with.
#[derive(Clone, Default)]
struct Setup {
    notes: Vec<PianoNote>,
    ghosts: Vec<PianoNote>,
    ghosts_pickable: bool,
    time_selection: Option<TimeRange>,
    channel: Option<egui::Color32>,
    groups: Vec<(craft_ui::style::DataColor, String)>,
    levels: bool,
    prefer_selected_stem: bool,
    /// The gutter's keys, when the roll shows one.
    gutter: Option<RangeInclusive<u8>>,
    fit_keyboard: bool,
    uniform_cells: bool,
    end: Option<Tick>,
    scale: Option<([bool; 12], u8)>,
    held: Vec<u8>,
    /// Whether a cursor and its anchor are bound.
    cursor: bool,
    /// The top key.
    top: f32,
    /// Who runs the cursor's editing keys.
    edit_keys: EditKeys,
    /// The roll takes its own row height: the host gives none.
    own_rows: bool,
    /// An app's change to the look.
    look: Option<&'static Adjust<PianoRollStyle>>,
    /// The tool a press on the grid uses.
    tool: NoteTool,
}

/// What the host keeps and what the roll reported, pass by pass.
#[derive(Default)]
struct Host {
    view: Option<TimeView>,
    top: f32,
    cursor: (Tick, u8),
    anchor: Option<(Tick, u8)>,
    selection: Vec<u64>,
    roll: Option<Id>,
    release_keyboard: bool,
    note_rows: Vec<Option<egui::Rangef>>,
    /// The row heights the roll asked its host to keep.
    asked_rows: Vec<f32>,
    /// Asks for a second pass in the next frame's first pass.
    rerun: bool,
    edits: Vec<EditEvent<NoteEdit>>,
    places: Vec<(Tick, u8, GestureId)>,
    selects: Vec<SelectionChange<u64>>,
    ghosts: Vec<u64>,
    levels: Vec<EditEvent<(u64, f32)>>,
    /// The host's grid commands that ran.
    commands: Vec<TrialGrid>,
    /// The cells Enter or Insert reported on an empty cell.
    activated: Vec<(Tick, u8)>,
    erased: Vec<u64>,
    /// The cuts the Slice tool reported.
    slices: Vec<(Vec<u64>, Tick)>,
    /// The notes whose properties the roll asked to open.
    opened: Vec<u64>,
    /// The app's list row (`size.row.item`) and plot (`size.plot.height`) heights, as the roll's pass saw them.
    sizes: (f32, f32),
}

/// A roll in a time view of 100 points a second, its host applying selections and its cursor binds, as an app does.
struct Roll {
    fixture: Fixture,
    host: Rc<RefCell<Host>>,
}

impl Roll {
    fn new(setup: Setup) -> Self {
        let host = Rc::new(RefCell::new(Host { top: setup.top, cursor: (Tick::ZERO, 60), ..Host::default() }));
        let held = host.clone();
        let divisions: Arc<dyn TimeDivisions> = Arc::new(FourFour);
        let mut fixture = Fixture::new(move |ui| show_roll(ui, &setup, &held, &divisions));
        fixture.room(vec2(640.0, 520.0)).settle();
        Roll { fixture, host }
    }
}

/// The host's grid commands of a roll that leaves its editing keys to them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "trialGrid", scope = "trial.pianoRoll")]
#[non_exhaustive]
pub enum TrialGrid {
    #[command(label = "Add note at cursor", default = "Insert")]
    AddNote,
    #[command(label = "Move notes right", default = "Alt+Right")]
    MoveRight,
    #[command(label = "Lengthen notes", default = "=")]
    Lengthen,
    #[command(label = "Delete notes at cursor", default = "Delete")]
    DeleteNotes,
    #[command(label = "Transpose up", default = "Shift+Up")]
    TransposeUp,
    #[command(label = "Pick at cursor", default = "Enter")]
    PickAtCursor,
    #[command(label = "Move notes up an octave", default = "Alt+Up")]
    OctaveUp,
    #[command(label = "Move notes down an octave", default = "Alt+Down")]
    OctaveDown,
}

/// The roll of [`Roll::new`] in its time view, its reports kept in `held`.
fn show_roll(ui: &mut egui::Ui, setup: &Setup, held: &Rc<RefCell<Host>>, divisions: &Arc<dyn TimeDivisions>) {
    {
        {
            let mut host = held.borrow_mut();
            if std::mem::take(&mut host.rerun) {
                ui.ctx().request_discard("the trial runs this pass again");
            }
            let env = craft_ui::runtime::env::Env::of(ui);
            let size = &env.tokens.tokens().size;
            host.sizes = (size.row.item, size.plot.height);
            let mut targets = SnapTargets::new();
            targets.grid(Arc::clone(divisions));
            for n in 0..64 {
                targets.push(beats(n));
            }
            let selection = host.selection.clone();
            let Host { view, top, cursor, anchor, .. } = &mut *host;
            let view = view.get_or_insert_with(|| TimeView::new(Tick::ZERO, POINTS_PER_SECOND));
            let mut ran = Vec::new();
            let mut shown = TimelineView::new("Time", Bind::bound(view), TimeFormat::timecode(FrameRate::FPS_24), setup.end.unwrap_or(BAR * 16))
                .divisions(Arc::clone(divisions))
                .time_keys(TimeKeys::Cells)
                .show(ui, |ui, _| {
                    let mut roll = |ui: &mut egui::Ui| {
                        let roll = PianoRoll::new("Notes", &setup.notes[..], Bind::bound(&mut *top))
                            .automation_key("roll")
                            .color_groups(&setup.groups)
                            .fit_keyboard(setup.fit_keyboard)
                            .uniform_cells(setup.uniform_cells)
                            .ghosts(&setup.ghosts[..])
                            .ghosts_pickable(setup.ghosts_pickable)
                            .selection(&selection[..])
                            .snap(&targets)
                            .tool(setup.tool)
                            .edit_keys(setup.edit_keys);
                        let roll = match setup.channel {
                            Some(color) => roll.note_color(color).shade_by_level(true),
                            None => roll,
                        };
                        let roll = match setup.time_selection {
                            Some(span) => roll.time_selection(span),
                            None => roll,
                        };
                        let roll = if setup.fit_keyboard { roll.sizing(Sizing::Fill) } else { roll };
                        let roll = if setup.own_rows { roll } else { roll.key_height(0.0) };
                        let roll = match setup.look {
                            Some(look) => roll.adjust(look),
                            None => roll,
                        };
                        let roll = match &setup.gutter {
                            Some(keys) => roll.keys(PianoKeys::new("Keys", keys.clone()).held(&setup.held)),
                            None => roll,
                        };
                        let roll = match setup.scale {
                            Some((mask, root)) => roll.scale(mask).scale_root(root),
                            None => roll,
                        };
                        let roll = if setup.levels {
                            roll.levels(NoteLevels::new("Velocity", false).prefer_selected_stem(setup.prefer_selected_stem))
                        } else {
                            roll
                        };
                        let roll = if setup.cursor { roll.cursor(Bind::bound(&mut *cursor)).cursor_anchor(Bind::bound(&mut *anchor)) } else { roll };
                        roll.show(ui)
                    };
                    if setup.edit_keys != EditKeys::Commands {
                        return Some(roll(ui));
                    }
                    // The host's grid commands run in its scope around the roll, inside the time view's own scope.
                    Stack::new()
                        .fill()
                        .command_scope(<TrialGrid as CommandSet>::SCOPE)
                        .show(ui, |ui, cx| {
                            while let Some((command, _)) = cx.take_command::<TrialGrid>() {
                                ran.push(command);
                            }
                            roll(ui)
                        })
                        .inner
                });
            let _ = shown.settle(|_, out| {
                let Some(out) = out else { return };
                host.roll = Some(out.response.id);
                host.release_keyboard |= out.release_keyboard;
                host.asked_rows.extend(out.key_height);
                if setup.fit_keyboard || setup.look.is_some() {
                    host.note_rows = setup.notes.iter().map(|note| out.key_row(note.key)).collect();
                }
                host.edits.extend(out.edit.clone());
                host.places.extend(out.place.iter().copied());
                host.ghosts.extend(out.ghost);
                host.levels.extend(out.level.clone());
                host.activated.extend(out.activate);
                host.erased.extend(out.erase.iter().copied());
                host.slices.extend(out.slice.clone());
                host.opened.extend(out.open);
                if let Some(change) = out.select.clone() {
                    match &change {
                        SelectionChange::Set(ids) => host.selection = ids.clone(),
                        SelectionChange::Clear => host.selection.clear(),
                        SelectionChange::Toggle(id) => match host.selection.iter().position(|held| held == id) {
                            Some(at) => {
                                host.selection.remove(at);
                            }
                            None => host.selection.push(*id),
                        },
                        _ => {}
                    }
                    host.selects.push(change);
                }
            });
            host.commands.extend(ran);
        }
    }
}

impl Roll {
    /// The roll's id.
    fn id(&self) -> Id {
        self.host.borrow().roll.expect("the roll was shown")
    }

    /// The rect the pointer hits for the roll's part `part`.
    fn part(&self, part: impl Into<PartRef>) -> Rect {
        let part = part.into();
        self.fixture.part_rect(self.id(), part).unwrap_or_else(|| panic!("the roll has the part {part:?}"))
    }

    /// The rect of the note at `index` of `notes`.
    fn note(&self, index: u64) -> Rect {
        self.part(PartKey::new("note").at(index))
    }

    /// The edits reported since the last call.
    fn take_edits(&self) -> Vec<EditEvent<NoteEdit>> {
        std::mem::take(&mut self.host.borrow_mut().edits)
    }
}

/// The one gesture `edits` hold: every event carries one gesture id, it begins once and ends once, and the end is
/// `phase`; returns the end.
fn one_gesture(edits: &[EditEvent<NoteEdit>], phase: GesturePhase) -> EditEvent<NoteEdit> {
    let ids: Vec<_> = edits.iter().map(EditEvent::id).collect();
    assert!(ids.first().is_some_and(Option::is_some) && ids.windows(2).all(|pair| pair[0] == pair[1]), "one gesture: {edits:?}");
    let count = |wanted: GesturePhase| edits.iter().filter(|edit| edit.phase() == Some(wanted)).count();
    assert_eq!(count(GesturePhase::Begin), 1, "the gesture begins once: {edits:?}");
    let ends = count(GesturePhase::Commit) + count(GesturePhase::Cancel);
    assert_eq!(ends, 1, "the gesture ends once: {edits:?}");
    let end = edits.last().cloned().expect("the gesture reported");
    assert_eq!(end.phase(), Some(phase), "the gesture ends as {phase:?}: {edits:?}");
    end
}

#[trial]
fn uniform_grid_reports_the_same_columns_including_a_partial_last_cell() {
    let columns = |uniform_cells, end| {
        let roll = Roll::new(Setup { uniform_cells, end: Some(end), ..Setup::default() });
        let tree = roll.fixture.tree();
        let node = tree.find_key("roll").into_iter().next().expect("the roll");
        tree.grid_of(node).column_count.expect("the grid size")
    };
    let full = beats(31);
    let partial = full + Tick(1);
    assert_eq!(columns(true, full), columns(false, full));
    assert_eq!(columns(true, partial), columns(false, partial));
    assert!(columns(true, partial) > columns(true, full));
}

/// The lane can show pan while the note keeps its velocity shade. Its stem still identifies the channel.
#[trial]
fn a_note_keeps_its_channel_and_velocity_when_the_lane_edits_another_value() {
    let sample = |channel, level, velocity| {
        let note = PianoNote::new(1, beats(1), BEAT, 60).level(level).velocity(velocity);
        let mut roll = Roll::new(Setup { channel: Some(channel), notes: vec![note], levels: true, top: 66.0, ..Setup::default() });
        let note = roll.note(0);
        let lane = roll.part(PartKey::new("lane"));
        let shapes = roll.fixture.frame_shapes();
        let face = shapes
            .iter()
            .rev()
            .find_map(|shape| match shape {
                egui::Shape::Rect(rect) if rect.rect.contains(note.center()) && rect.fill.a() > 0 => Some(rect.fill),
                _ => None,
            })
            .expect("a filled note");
        let head = shapes
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Circle(circle) if lane.contains(circle.center) => Some((circle.fill, circle.center.y)),
                _ => None,
            })
            .expect("a stem head");
        (face, head.0, head.1)
    };
    let (loud, stem, low) = sample(egui::Color32::RED, 0.25, 1.0);
    let (same, _, high) = sample(egui::Color32::RED, 0.75, 1.0);
    let (quiet, same_stem, _) = sample(egui::Color32::RED, 0.25, 0.25);
    let (other, other_stem, _) = sample(egui::Color32::BLUE, 0.25, 1.0);
    assert!(low > high && same == loud, "only the lane follows the edited level");
    assert!(quiet != loud && stem == same_stem, "velocity shades the note alone");
    assert!(other != loud && other_stem != stem, "the note and stem both follow the channel");
}

/// A selected note keeps its group's colour. The other notes in the same roll use their own
/// groups, or the channel, and the same group follows each note into the level lane and access tree.
#[trial]
fn named_note_groups_follow_the_note_into_the_lane_and_its_access_name() {
    use egui::{Color32, Shape};
    let notes = [0, 1, 2, u8::MAX, 1]
        .into_iter()
        .enumerate()
        .map(|(i, group)| {
            PianoNote::new(i as u64, beats(i as i64 + 1), BEAT, 60).level(0.5).velocity(if i == 4 { 0.25 } else { 1.0 }).color_group(group)
        })
        .collect();
    let groups = vec![(Color32::GREEN.into(), "Brass".to_owned()), (Color32::BLUE.into(), "Strings".to_owned())];
    let mut roll = Roll::new(Setup { channel: Some(Color32::RED), notes, groups, levels: true, top: 66.0, ..Setup::default() });
    roll.host.borrow_mut().selection = vec![1];
    roll.fixture.idle(2);
    let lane = roll.part(PartKey::new("lane"));
    let shapes = roll.fixture.frame_shapes();
    let tree = roll.fixture.tree();
    let marks = |i| {
        let note = roll.note(i);
        let face = shapes
            .iter()
            .rev()
            .find_map(|shape| match shape {
                Shape::Rect(r) if r.rect.contains(note.center()) && r.fill.a() > 0 => Some(r.fill),
                _ => None,
            })
            .expect("a filled note");
        let stem = shapes
            .iter()
            .find_map(|shape| match shape {
                Shape::Circle(c) if lane.contains(c.center) && (c.center.x - note.left()).abs() < 1.0 => Some(c.fill),
                _ => None,
            })
            .expect("the stem at the note's start");
        let node = tree.find_key(&format!("roll.note{i}")).into_iter().next().expect("a note in view");
        (face, stem, tree.name_of(node).unwrap().to_owned())
    };
    let normal = marks(0);
    assert_eq!(marks(3), normal, "an unknown group falls back to the channel");
    assert_eq!(marks(1), (Color32::GREEN, Color32::GREEN, format!("{}, Brass", normal.2)));
    assert_eq!(marks(2), (Color32::BLUE, Color32::BLUE, format!("{}, Strings", normal.2)));
    let quiet = marks(4);
    assert_ne!(quiet.0, Color32::GREEN, "the note still follows its velocity");
    assert_eq!(quiet.1, Color32::GREEN, "the stem keeps its group");
}

/// C major has the same pitches as the white keys. Even here the scale must read on both the grid
/// and the keys, with a stronger wash at the tonic and no change to the key being played.
#[trial]
fn c_major_lights_the_white_keys_and_their_rows_without_hiding_a_held_key() {
    let sample = |scale| {
        let mut roll = Roll::new(Setup { scale, held: vec![64], gutter: Some(55..=67), top: 67.0, own_rows: true, ..Setup::default() });
        let grid = roll.part(PartKey::new("grid"));
        let shapes = roll.fixture.frame_clipped_shapes();
        let fill = |at: Pos2| {
            shapes
                .iter()
                .rev()
                .find_map(|(clip, shape)| match shape {
                    egui::Shape::Rect(rect) if clip.contains(at) && rect.rect.contains(at) && rect.fill.a() > 0 => Some(rect.fill),
                    _ => None,
                })
                .expect("the key or its row has a fill")
        };
        ["C5", "D5", "C#5", "E5"].map(|name| {
            let key = roll.fixture.by_label(name).expect("a key in the gutter").rect.center();
            (fill(key), fill(pos2(grid.center().x, key.y)))
        })
    };
    let major = [true, false, true, false, true, true, false, true, false, true, false, true];
    let [c, d, sharp, held] = sample(None);
    let [root, degree, outside, sounding] = sample(Some((major, 0)));
    assert_ne!(root.0, c.0, "the root key lights up");
    assert_ne!(degree.0, d.0, "another scale key lights up");
    assert_ne!(root.1, c.1, "the root also lights its row");
    assert_ne!(degree.1, d.1, "the scale also shows on the grid");
    assert!(root.1.a() > degree.1.a(), "the root stands out among the scale rows");
    assert_eq!(outside, sharp, "a key outside the scale and its row stay unchanged");
    assert_ne!(sounding.0, degree.0, "a held key still stands out");
    assert_eq!(sounding.0, held.0, "playing a key takes precedence over the scale");
}

/// The pitch bands must leave the time divisions visible beside the key gutter. The note names
/// belong on the notes as well as on the keys.
#[trial]
fn the_pitch_rows_show_a_named_note_between_the_beats_it_covers() {
    let note = PianoNote::new(7, beats(2), beats(2), 60);
    let time_selection = Some(TimeRange::new(note.start, note.len));
    let roll = Roll::new(Setup { notes: vec![note], time_selection, gutter: Some(55..=67), top: 63.0, own_rows: true, ..Setup::default() });
    let note = roll.note(0);
    let grid = roll.part(PartKey::new("grid"));
    assert!(roll.fixture.texts().iter().any(|text| text.text == "C5" && note.contains(text.rect.center())), "pitch missing inside {note:?}");
    // A time selection spanning the same beats as the note covers every pitch at just those times.
    let shaded = roll.fixture.shape_bounds().iter().any(|band| {
        (band.left() - note.left()).abs() <= 1.0
            && (band.right() - note.right()).abs() <= 1.0
            && (band.top() - grid.top()).abs() <= 1.0
            && (band.bottom() - grid.bottom()).abs() <= 1.0
    });
    assert!(shaded, "no time selection aligned to {note:?} across {grid:?}");
    // The note starts on a beat and ends at a bar. The host timeline's own lines start before the gutter.
    for edge in [note.left(), note.right()] {
        let division = roll.fixture.shape_bounds().iter().any(|line| {
            line.width() < note.height()
                && line.y_range().contains(grid.center().y)
                && line.height() >= grid.height() - 1.0
                && (line.center().x - edge).abs() <= 1.0
        });
        assert!(division, "no time division at {edge} in {grid:?}");
    }
}

/// An end drag resizes the note to a snapped end and a body drag moves it to the row under the pointer, snapped, each
/// one gesture, and Escape restores; the note's rect and the gutter's row for its key share one y range.
#[trial]
fn a_note_edge_resizes_and_its_body_moves_on_the_pitch_rows() {
    let note = PianoNote::new(7, beats(2), beats(2), 60);
    let mut roll = Roll::new(Setup { notes: vec![note.clone()], gutter: Some(55..=67), top: 63.0, ..Setup::default() });

    // The PitchRows handshake: the note and its key stand level.
    let rect = roll.note(0);
    let key = roll.fixture.part_rect(roll.id().with("keys"), PartKey::new("key").at(60)).expect("the gutter has a row for C5");
    assert!((rect.top() - key.top()).abs() < 0.5 && (rect.bottom() - key.bottom()).abs() < 0.5, "the note {rect:?} is level with its key {key:?}");
    let beat = rect.width() / 2.0;
    let row = rect.height();

    // The end grab, dragged a beat and a bit to the right: the end snaps to the beat.
    let end = pos2(rect.right() - 1.0, rect.center().y);
    roll.fixture.drag_at(end, vec2(beat + beat / 8.0, 0.0));
    let committed = one_gesture(&roll.take_edits(), GesturePhase::Commit);
    match committed.value() {
        Some(NoteEdit::Resize { notes, dlen, .. }) => {
            assert_eq!(notes, &vec![note.id], "the resize names the dragged note");
            assert!(*dlen > Tick::ZERO, "the note grew: {dlen:?}");
            assert_eq!((note.start + note.len + *dlen).0.rem_euclid(BEAT.0), 0, "the end snapped to a beat: {dlen:?}");
        }
        other => panic!("an end drag resizes: {other:?}"),
    }
    roll.fixture.idle(60);

    // The body, dragged a beat and a bit right and two rows down: the start snaps and the key is the row's.
    let body = rect.center();
    roll.fixture.drag_at(body, vec2(beat + beat / 8.0, row * 2.0));
    let committed = one_gesture(&roll.take_edits(), GesturePhase::Commit);
    match committed.value() {
        Some(NoteEdit::Move { notes, dt, dkey }) => {
            assert_eq!(notes, &vec![note.id], "the move names the dragged note");
            assert!(*dt > Tick::ZERO && (note.start + *dt).0.rem_euclid(BEAT.0) == 0, "the start moved right onto a beat: {dt:?}");
            assert_eq!(*dkey, -2, "the key is the row under the pointer, two below");
        }
        other => panic!("a body drag moves: {other:?}"),
    }
    roll.fixture.idle(60);

    // Escape mid-drag restores the note as it was.
    roll.fixture.drag_hold_at(body, vec2(beat, row));
    roll.fixture.key(Key::Escape, Modifiers::NONE);
    roll.fixture.release_at(body + vec2(beat, row));
    let cancelled = one_gesture(&roll.take_edits(), GesturePhase::Cancel);
    match cancelled.landed() {
        Some(NoteEdit::Move { dt, dkey, .. }) => assert!(*dt == Tick::ZERO && *dkey == 0, "Escape restores: {cancelled:?}"),
        other => panic!("the cancel restores the move's start: {other:?}"),
    }
}

/// Regression (K05): a roll whose host gives no row height took the tallest list row for its key rows and a plot's
/// height for its velocity lane, so it showed far fewer keys over a lane twice production's height. Its rows now stand
/// shorter than a list row and its lane shorter than a plot.
#[trial]
fn a_roll_with_its_own_rows_has_rows_shorter_than_a_list_row_over_a_lane_shorter_than_a_plot() {
    let note = PianoNote::new(1, beats(0), BEAT, 60);
    let roll = Roll::new(Setup { notes: vec![note], levels: true, top: 66.0, own_rows: true, ..Setup::default() });
    let (list_row, plot) = roll.host.borrow().sizes;
    let row = roll.note(0).height();
    let lane = roll.part(PartKey::new("lane")).height();
    assert!(row > 0.0 && row < list_row, "a key row ({row}) is shorter than a list row ({list_row})");
    assert!(lane > 0.0 && lane < plot, "the velocity lane ({lane}) is shorter than a plot ({plot})");
}

/// With the ghosts locked a press over a ghost reaches the grid under it, and with them pickable it reports the
/// ghost; in both a note over a ghost wins.
#[trial]
fn a_locked_ghost_is_drawn_through_and_an_unlocked_one_is_picked() {
    // The ghost spans beats 1 to 4 on D5; the note covers beats 3 and 4 over it.
    let ghost = PianoNote::new(90, beats(1), beats(3), 62);
    let note = PianoNote::new(3, beats(3), beats(1), 62);
    for pickable in [false, true] {
        let mut roll =
            Roll::new(Setup { notes: vec![note.clone()], ghosts: vec![ghost.clone()], ghosts_pickable: pickable, top: 63.0, ..Setup::default() });
        let rect = roll.note(0);
        let beat = rect.width();
        // On the ghost alone, halfway through its second beat, before the note.
        let on_ghost = pos2(rect.left() - beat * 1.5, rect.center().y);
        roll.fixture.click_at(on_ghost);
        roll.fixture.idle(60);
        {
            let host = roll.host.borrow();
            if pickable {
                assert_eq!(host.ghosts, [ghost.id], "a pickable ghost reports the press");
                assert!(host.places.is_empty(), "the press on a pickable ghost places nothing: {:?}", host.places);
            } else {
                assert!(host.ghosts.is_empty(), "a locked ghost reports nothing: {:?}", host.ghosts);
                assert!(host.places.iter().any(|(_, key, _)| *key == ghost.key), "the press reached the grid under the ghost: {:?}", host.places);
            }
        }
        roll.host.borrow_mut().places.clear();
        roll.host.borrow_mut().ghosts.clear();

        // On the note over the ghost.
        roll.fixture.click_at(rect.center());
        roll.fixture.idle(60);
        let host = roll.host.borrow();
        assert!(host.ghosts.is_empty(), "pickable {pickable}: the note over the ghost wins: {:?}", host.ghosts);
        assert!(host.places.is_empty(), "pickable {pickable}: the press on the note places nothing: {:?}", host.places);
        assert_eq!(host.selection, [note.id], "pickable {pickable}: the press picked the note");
    }
}

/// The note ids the level events name.
fn level_notes(levels: &[EditEvent<(u64, f32)>]) -> Vec<u64> {
    let mut ids: Vec<u64> = levels
        .iter()
        .filter_map(|event| match event {
            EditEvent::Begin { before: Mixed::Same((id, _)), .. } => Some(*id),
            event => event.landed().map(|(id, _)| *id),
        })
        .collect();
    ids.dedup();
    ids
}

/// A press in the lane at a note's start edits that note's level, and of two notes at one start only one changes.
#[trial]
fn a_stem_edit_addresses_the_note_at_its_start() {
    let first = PianoNote::new(1, beats(2), beats(1), 61).level(0.2);
    let second = PianoNote::new(2, beats(2), beats(1), 63).level(0.8);
    let long = PianoNote::new(3, beats(4), beats(3), 62).level(0.3);
    let mut roll = Roll::new(Setup { notes: vec![first.clone(), second.clone(), long.clone()], levels: true, top: 64.0, ..Setup::default() });
    let lane = roll.part(PartKey::new("lane"));

    // The long note's start, where its rect begins and far from its middle: an upward drag raises its level.
    let start = roll.note(2).left();
    let from = pos2(start + 1.0, lane.center().y);
    roll.fixture.drag_at(from, vec2(0.0, -lane.height() * 0.3));
    let levels = std::mem::take(&mut roll.host.borrow_mut().levels);
    assert_eq!(level_notes(&levels), [long.id], "the press at the long note's start edits it alone: {levels:?}");
    match levels.last() {
        Some(EditEvent::Commit { after: (_, level), .. }) => assert!(*level > long.level, "the drag up raised the level: {level}"),
        other => panic!("the lane drag commits: {other:?}"),
    }
    roll.fixture.idle(60);

    // Two notes at one start: the press edits one of them.
    let start = roll.note(0).left();
    assert!((start - roll.note(1).left()).abs() < 0.5, "the two notes start together");
    roll.fixture.drag_at(pos2(start + 1.0, lane.center().y), vec2(0.0, lane.height() * 0.2));
    let levels = std::mem::take(&mut roll.host.borrow_mut().levels);
    let edited = level_notes(&levels);
    assert!(edited.len() == 1 && [first.id, second.id].contains(&edited[0]), "one of the two notes changes: {levels:?}");
}

/// A chord can have several stems at the same position. Only the handle
/// picked at press time follows the drag, even past another chord member.
#[trial]
fn a_chord_stem_can_prefer_selection_then_the_closest_handle() {
    for (prefer, selected, expected) in [(false, None, 11), (true, None, 22), (true, Some(11), 11)] {
        let notes = vec![PianoNote::new(11, beats(2), BEAT, 61).level(0.2), PianoNote::new(22, beats(2), BEAT, 63).level(0.8)];
        let mut roll = Roll::new(Setup { notes, levels: true, prefer_selected_stem: prefer, top: 64.0, ..Setup::default() });
        roll.host.borrow_mut().selection.extend(selected);
        roll.fixture.idle(2);
        let lane = roll.part(PartKey::new("lane"));
        let from = pos2(roll.note(0).left() + 1.0, lane.top() + lane.height() * 0.2);
        roll.fixture.drag_at(from, vec2(0.0, lane.height() * 0.65));
        let levels = std::mem::take(&mut roll.host.borrow_mut().levels);
        assert_eq!(level_notes(&levels), [expected]);
        assert!(matches!(levels.last(), Some(EditEvent::Commit { .. })));
    }
}

/// The notes and change of length of a resize edit.
fn resize_of(edit: &EditEvent<NoteEdit>) -> (Vec<u64>, Tick) {
    match edit.value() {
        Some(NoteEdit::Resize { notes, dlen, .. }) => (notes.clone(), *dlen),
        other => panic!("an end drag resizes: {other:?}"),
    }
}

/// An end drag on a selected note takes hold of the whole selection: while held it only previews (no commit, the host's
/// notes unchanged), and its release commits once, every held note's length changed by the grabbed note's change to
/// its snapped end. A release back near where the drag began commits no change (LoopCraft #64).
#[trial]
fn an_end_drag_resizes_the_whole_selection_once_on_release_and_a_release_near_its_start_changes_nothing() {
    let (first, second, other) =
        (PianoNote::new(1, beats(0), beats(2), 60), PianoNote::new(2, beats(4), beats(2), 62), PianoNote::new(3, beats(8), beats(1), 64));
    let mut roll = Roll::new(Setup { notes: vec![first.clone(), second.clone(), other.clone()], top: 66.0, ..Setup::default() });
    roll.host.borrow_mut().selection = vec![1, 2];
    roll.fixture.idle(2);
    let tree = roll.fixture.tree();
    for (index, note) in [first.id, second.id, other.id].into_iter().enumerate() {
        let key = format!("roll.note{index}");
        let node = tree.find_key(&key).into_iter().next().expect("the visible note");
        assert_eq!(tree.toggled_of(node), Some(Mixed::Same(roll.host.borrow().selection.contains(&note))), "{key}");
    }
    let rect = roll.note(1);
    let beat = rect.width() / 2.0;
    let end = pos2(rect.right() - 1.0, rect.center().y);

    roll.fixture.drag_hold_at(end, vec2(beat * 2.0 + beat / 8.0, 0.0));
    let held = roll.take_edits();
    assert!(!held.is_empty() && held.iter().all(|edit| edit.phase() != Some(GesturePhase::Commit)), "a held resize commits nothing: {held:?}");
    let (notes, dlen) = resize_of(held.last().expect("the drag reported"));
    assert_eq!(notes, vec![1, 2], "the resize holds the whole selection");
    assert_eq!(dlen, beats(2), "the preview's change is the grabbed note's, to the snapped end");
    roll.fixture.release_at(end + vec2(beat * 2.0 + beat / 8.0, 0.0));
    let committed = one_gesture(&[held, roll.take_edits()].concat(), GesturePhase::Commit);
    assert!(matches!(committed.value(), Some(NoteEdit::Resize { note: 2, .. })), "the second selected note was grabbed");
    assert_eq!(resize_of(&committed), (vec![1, 2], beats(2)), "the release commits once, to every note it held");
    roll.fixture.idle(60);

    roll.fixture.drag_hold_at(end, vec2(beat * 3.0, 0.0));
    roll.fixture.release_at(end + vec2(2.0, 0.0));
    let committed = one_gesture(&roll.take_edits(), GesturePhase::Commit);
    assert_eq!(resize_of(&committed).1, Tick::ZERO, "a release back near where the drag began changes nothing");
}

/// A selected note already shorter than a grid cell stays as short in the preview while the selection is shortened, and
/// grows by the drag when it is lengthened: it never jumps to the cell.
#[trial]
fn a_held_resize_previews_a_note_shorter_than_a_cell_without_growing_it_to_the_cell() {
    let long = PianoNote::new(1, beats(0), beats(3), 60);
    let short = PianoNote::new(2, beats(4) + Tick(BEAT.0 / 4), Tick(BEAT.0 / 4), 62);
    for lengthen in [false, true] {
        let mut roll = Roll::new(Setup { notes: vec![long.clone(), short.clone()], top: 64.0, ..Setup::default() });
        roll.host.borrow_mut().selection = vec![1, 2];
        roll.fixture.idle(2);
        let (held, note) = (roll.note(0), roll.note(1));
        let beat = held.width() / 3.0;
        // How far right anything that starts where the short note does is drawn, on the short note's row.
        let reach = |roll: &Roll| {
            let shapes = roll.fixture.shape_bounds();
            let own = shapes.iter().filter(|shape| (shape.left() - note.left()).abs() <= 2.0 && note.y_range().contains(shape.center().y));
            own.map(|shape| shape.right()).fold(f32::MIN, f32::max)
        };
        let before = reach(&roll);
        let by = if lengthen { beat } else { -beat };
        roll.fixture.drag_hold_at(pos2(held.right() - 1.0, held.center().y), vec2(by, 0.0));
        assert_eq!(resize_of(roll.take_edits().last().expect("the drag reported")).1, if lengthen { BEAT } else { Tick::ZERO - BEAT });
        let grown = reach(&roll) - before;
        if lengthen {
            assert!((grown - beat).abs() <= 2.0, "the short note grows by the drag's beat of {beat} points: {grown}");
        } else {
            assert!(grown.abs() <= 2.0, "the short note keeps its length: it grew {grown} points");
        }
    }
}

/// Escape pressed in the frame the held resize is let go cancels it: no length changes, whatever the release does
/// (LoopCraft #64: "escape with the release in one frame changes nothing").
#[trial]
fn escape_in_the_frame_of_a_resizes_release_cancels_it() {
    let note = PianoNote::new(1, beats(0), beats(2), 60);
    let mut roll = Roll::new(Setup { notes: vec![note], top: 62.0, ..Setup::default() });
    let rect = roll.note(0);
    let end = pos2(rect.right() - 1.0, rect.center().y);
    let to = end + vec2(rect.width(), 0.0);
    roll.fixture.drag_hold_at(end, to - end);
    roll.fixture.frame(vec![input::key_press(Key::Escape, Modifiers::NONE), craft_ui::testing::pointer::release(to)]);
    roll.fixture.idle(4);
    let edits = roll.take_edits();
    one_gesture(&edits, GesturePhase::Cancel);
    assert!(edits.iter().all(|edit| edit.phase() != Some(GesturePhase::Commit)), "nothing commits: {edits:?}");
}

/// The keyboard and the first tick meet without a gap. A press on the boundary belongs to
/// the grid even beside a black key, whose hit priority normally beats a white key's.
#[trial]
fn the_left_edge_of_the_note_grid_places_the_first_tick_beside_the_keys() {
    for key in [60_u8, 61] {
        let mut roll = Roll::new(Setup { gutter: Some(48..=72), top: 63.0, ..Setup::default() });
        let grid = roll.part(PartKey::new("grid"));
        let row = roll.fixture.part_rect(roll.id().with("keys"), PartKey::new("key").at(u64::from(key))).expect("a visible key");
        let start = pos2(grid.left(), row.center().y);
        roll.fixture.click_at(start - vec2(1.0, 0.0));
        roll.fixture.idle(30);
        assert!(roll.host.borrow().places.is_empty(), "inside the keyboard");
        roll.fixture.click_at(start);
        roll.fixture.idle(30);
        let placed: Vec<_> = roll.host.borrow().places.iter().map(|(tick, key, _)| (*tick, *key)).collect();
        assert_eq!(placed, [(Tick::ZERO, key)], "on the grid edge beside key {key}");
    }
}

/// With the rows scrolled by part of a row, a press on the empty grid places its note on the row under the pointer, the
/// row the gutter shows there (LoopCraft #130: rows stay put after scrolling).
#[trial]
fn a_press_places_on_the_row_under_the_pointer_while_the_rows_are_scrolled_by_part_of_a_row() {
    let mut roll = Roll::new(Setup { gutter: Some(48..=72), top: 63.4, ..Setup::default() });
    let keys = roll.id().with("keys");
    let rows: Vec<(u8, Rect)> =
        (48u8..=72).filter_map(|key| Some((key, roll.fixture.part_rect(keys, PartKey::new("key").at(u64::from(key)))?))).collect();
    assert!(rows.len() >= 3, "the gutter shows rows: {rows:?}");
    for (key, row) in rows.into_iter().filter(|(_, row)| row.height() > 2.0).take(4) {
        for y in [row.top() + 1.0, row.center().y, row.bottom() - 1.0] {
            roll.host.borrow_mut().places.clear();
            roll.fixture.click_at(pos2(row.right() + 200.0, y));
            roll.fixture.idle(30);
            let placed: Vec<u8> = roll.host.borrow().places.iter().map(|(_, key, _)| *key).collect();
            assert_eq!(placed, [key], "a press at {y} in the row of {key} places there");
        }
    }
}

/// A roll that leaves its editing keys to the host takes none of them: Insert, Alt+Right, =, Delete and Enter run the host's
/// commands in the scope around it and the roll reports no edit, while the arrows still move its cursor; a rebound
/// command follows its new chord (LoopCraft #109: the grid keys as rebindable commands).
#[trial]
fn a_roll_that_leaves_its_editing_keys_to_the_host_runs_its_commands_and_keeps_the_cursor() {
    let note = PianoNote::new(1, beats(1), beats(1), 60);
    let mut roll = Roll::new(Setup { notes: vec![note], cursor: true, top: 62.0, edit_keys: EditKeys::Commands, ..Setup::default() });
    let rect = roll.note(0);
    roll.fixture.click_at(pos2(rect.right() + rect.width() * 4.5, rect.center().y));
    roll.fixture.idle(60);
    let reset = |roll: &Roll| {
        let mut host = roll.host.borrow_mut();
        host.commands.clear();
        host.edits.clear();
        host.activated.clear();
        host.erased.clear();
    };
    reset(&roll);

    for (key, modifiers) in [
        (Key::Insert, Modifiers::NONE),
        (Key::ArrowRight, Modifiers::ALT),
        (Key::Equals, Modifiers::NONE),
        (Key::Delete, Modifiers::NONE),
        (Key::Enter, Modifiers::NONE),
    ] {
        roll.fixture.key(key, modifiers);
    }
    {
        let host = roll.host.borrow();
        assert_eq!(
            host.commands,
            [TrialGrid::AddNote, TrialGrid::MoveRight, TrialGrid::Lengthen, TrialGrid::DeleteNotes, TrialGrid::PickAtCursor],
            "each key runs the host's command"
        );
        assert!(host.edits.is_empty() && host.activated.is_empty() && host.erased.is_empty(), "the roll reports no edit of its own");
    }
    let before = roll.host.borrow().cursor;
    roll.fixture.key(Key::ArrowRight, Modifiers::NONE);
    assert!(roll.host.borrow().cursor.0 > before.0, "a plain arrow still moves the roll's cursor");

    let mut rebound = craft_keymap::Overrides::new();
    rebound.insert(TrialGrid::MoveRight.id(), vec!["Shift+Alt+Right".to_owned()]);
    roll.fixture.overrides(Arc::new(rebound));
    roll.fixture.idle(2);
    reset(&roll);
    roll.fixture.key(Key::ArrowRight, Modifiers::ALT);
    roll.fixture.key(Key::ArrowRight, Modifiers::ALT | Modifiers::SHIFT);
    assert_eq!(roll.host.borrow().commands, [TrialGrid::MoveRight], "the rebound command follows its new chord only");
}

/// Regression (L-208): the key table turned Alt+Up and Alt+Down into Open and Close on the focused roll, so the host's
/// commands bound to them never ran, while Alt+Right did. A roll that keeps no Alt with its arrows leaves all four to
/// the host, with the cursor shown or hidden.
#[trial]
fn alt_up_and_alt_down_run_the_hosts_commands_on_a_roll_that_leaves_its_editing_keys_to_it() {
    let note = PianoNote::new(1, beats(1), beats(1), 60);
    let mut roll = Roll::new(Setup { notes: vec![note], cursor: true, top: 62.0, edit_keys: EditKeys::Commands, ..Setup::default() });
    let rect = roll.note(0);
    roll.fixture.click_at(pos2(rect.right() + rect.width() * 4.5, rect.center().y));
    roll.fixture.idle(60);
    for shown in [false, true] {
        if shown {
            // A plain arrow shows the cursor.
            roll.fixture.key(Key::ArrowRight, Modifiers::NONE);
        }
        roll.host.borrow_mut().commands.clear();
        roll.fixture.key(Key::ArrowUp, Modifiers::ALT);
        roll.fixture.key(Key::ArrowDown, Modifiers::ALT);
        assert_eq!(roll.host.borrow().commands, [TrialGrid::OctaveUp, TrialGrid::OctaveDown], "Alt+Up and Alt+Down run the host's commands");
    }
}

/// The cursor's Shift and Ctrl arrows are the host's while the cursor is hidden: after a pointer press Shift+Up runs
/// the host's command bound to it and the cursor stays; once a plain arrow shows the cursor, Shift+Up is the cursor's
/// (LoopCraft L-54: production's keyboard and pointer modes of the roll).
#[trial]
fn the_cursors_modified_arrows_are_the_hosts_until_the_keyboard_shows_the_cursor() {
    let note = PianoNote::new(1, beats(1), beats(1), 60);
    let mut roll = Roll::new(Setup { notes: vec![note], cursor: true, top: 62.0, edit_keys: EditKeys::Commands, ..Setup::default() });
    let rect = roll.note(0);
    roll.fixture.click_at(pos2(rect.right() + rect.width() * 4.5, rect.center().y));
    roll.fixture.idle(60);

    let before = roll.host.borrow().cursor;
    roll.fixture.key(Key::ArrowUp, Modifiers::SHIFT);
    // The command's chord leaves the focus ring as it was, so the cursor stays hidden and the next one is the host's too.
    roll.fixture.key(Key::ArrowUp, Modifiers::SHIFT);
    {
        let host = roll.host.borrow();
        assert_eq!(host.commands, [TrialGrid::TransposeUp, TrialGrid::TransposeUp], "with the cursor hidden Shift+Up runs the host's command");
        assert_eq!(host.cursor, before, "the hidden cursor stays");
    }

    roll.fixture.key(Key::ArrowRight, Modifiers::NONE);
    roll.host.borrow_mut().commands.clear();
    let shown = roll.host.borrow().cursor;
    assert!(shown.0 > before.0, "a plain arrow moves the cursor");
    roll.fixture.key(Key::ArrowUp, Modifiers::SHIFT);
    let host = roll.host.borrow();
    assert!(host.commands.is_empty(), "the shown cursor keeps Shift+Up: {:?}", host.commands);
    assert!(host.cursor.1 > shown.1, "Shift+Up moves the shown cursor up a key");
}

/// One click on a note opens nothing; the second click of a double click opens that note's properties, once.
#[trial]
fn a_double_click_on_a_note_opens_it_once() {
    let note = PianoNote::new(4, beats(1), beats(1), 60);
    let mut roll = Roll::new(Setup { notes: vec![note], top: 62.0, ..Setup::default() });
    let at = roll.note(0).center();
    roll.fixture.click_at(at);
    assert!(roll.host.borrow().opened.is_empty(), "one click opens nothing");
    roll.fixture.click_at(at);
    roll.fixture.settle();
    assert_eq!(roll.host.borrow().opened, [4], "the double click opens the note once");
}

/// A key press and its release with `modifiers`, as two frames.
fn key_frames(key: Key, modifiers: Modifiers) -> [Vec<Event>; 2] {
    [vec![input::key_press(key, modifiers)], vec![focus::key_release(key, modifiers)]]
}

/// The first Shift move sets the anchor, each Shift move selects the notes in the box from the anchor to the cursor,
/// and a plain move clears the anchor. A pass the frame runs again moves nothing more.
#[trial]
fn shift_arrows_select_the_notes_in_the_box_from_the_anchor_and_a_plain_move_clears_it() {
    // C5 on beat 1, C#5 on beat 2, and C5 on beat 4, past the box.
    let notes = vec![PianoNote::new(1, beats(0), beats(1), 60), PianoNote::new(2, beats(1), beats(1), 61), PianoNote::new(3, beats(3), beats(1), 60)];
    let mut roll = Roll::new(Setup { notes, cursor: true, top: 62.0, ..Setup::default() });

    // Focus the roll with a click on the empty grid, beats past the last note on its row.
    let rect = roll.note(2);
    let empty: Pos2 = pos2(rect.right() + rect.width() * 2.5, rect.center().y);
    roll.fixture.click_at(empty);
    roll.fixture.idle(60);
    roll.host.borrow_mut().selects.clear();
    assert_eq!(roll.host.borrow().cursor, (Tick::ZERO, 60), "the click leaves the cursor where it was");

    // Shift+Right in a frame that runs twice: one cell, the anchor at the start.
    roll.fixture.hold(Modifiers::SHIFT);
    let [press, release] = key_frames(Key::ArrowRight, Modifiers::SHIFT);
    roll.host.borrow_mut().rerun = true;
    roll.fixture.frame(press);
    assert!(roll.fixture.passes() > 1, "the key's frame ran again");
    roll.fixture.frame(release);
    {
        let host = roll.host.borrow();
        assert_eq!(host.cursor, (beats(1), 60), "the pass run again did not move the cursor a second cell");
        assert_eq!(host.anchor, Some((Tick::ZERO, 60)), "the first Shift move anchors at the cell it left");
        assert_eq!(host.selects.last(), Some(&SelectionChange::Set(vec![1])), "the box over C5 holds the first note");
    }

    // Shift+Up: the box grows to C#5 and takes the second note, not the one past it.
    roll.fixture.key(Key::ArrowUp, Modifiers::NONE);
    {
        let host = roll.host.borrow();
        assert_eq!(host.cursor, (beats(1), 61), "Up steps to the key above");
        assert_eq!(host.anchor, Some((Tick::ZERO, 60)), "a further Shift move keeps the anchor");
        match host.selects.last() {
            Some(SelectionChange::Set(ids)) => {
                assert!(ids.contains(&1) && ids.contains(&2) && !ids.contains(&3), "the box holds the notes from the anchor to the cursor: {ids:?}");
            }
            other => panic!("a Shift move selects the box: {other:?}"),
        }
    }

    // A plain Right clears the anchor and the box.
    roll.fixture.hold(Modifiers::NONE);
    roll.fixture.key(Key::ArrowRight, Modifiers::NONE);
    let host = roll.host.borrow();
    assert_eq!(host.cursor, (beats(2), 61), "a plain move steps the cursor");
    assert_eq!(host.anchor, None, "a plain move clears the anchor");
    assert_eq!(host.selects.last(), Some(&SelectionChange::Clear), "a plain move clears the box");
}

/// The cuts the Slice tool reported since the last call, each with its notes sorted.
fn take_slices(roll: &Roll) -> Vec<(Vec<u64>, Tick)> {
    let mut slices = std::mem::take(&mut roll.host.borrow_mut().slices);
    for (notes, _) in &mut slices {
        notes.sort_unstable();
    }
    slices
}

/// Production 5c4766b, 2288750 (LoopCraft piano.rs `a_slice_dragged_across_a_chord_cuts_every_note_of_the_pitches_it_spans_in_one_step`):
/// a Slice drag down across a chord reports, once and only on its release, every note of the rows it spans that the
/// snapped time falls inside (a note that ends there and one above the span are left); the first move and the release
/// in one frame still cut; Escape before the release cuts nothing; a click cuts the one note it lands on.
#[trial]
fn a_slice_dragged_across_a_chord_cuts_every_note_of_the_rows_it_spans_once_on_release() {
    let chord = [(1, 60), (2, 64), (3, 67)].map(|(id, key)| PianoNote::new(id, beats(0), beats(4), key));
    let (short, above) = (PianoNote::new(4, beats(0), beats(2), 62), PianoNote::new(5, beats(0), beats(4), 72));
    let notes = [chord.to_vec(), vec![short, above]].concat();
    let mut roll = Roll::new(Setup { notes, tool: NoteTool::Slice, top: 74.0, ..Setup::default() });
    let low = roll.note(0);
    let (beat, row) = (low.width() / 4.0, low.height());
    // The centre of `key`'s row at `at` beats.
    let at = |at: f32, key: u8| pos2(low.left() + beat * at, low.center().y - row * (f32::from(key) - 60.0));
    let (from, to) = (at(2.3, 68), at(2.04, 59));

    roll.fixture.drag_hold_at(from, to - from);
    assert!(take_slices(&roll).is_empty(), "a held slice cuts nothing yet");
    roll.fixture.release_at(to);
    assert_eq!(take_slices(&roll), [(vec![1, 2, 3], beats(2))], "the release cuts the chord's notes once, on the beat nearest");

    // The first move and the release in one frame.
    roll.fixture.idle(4);
    roll.fixture.frame(vec![craft_ui::testing::pointer::moved(from)]);
    roll.fixture.frame(vec![craft_ui::testing::pointer::press(from)]);
    roll.fixture.frame(vec![craft_ui::testing::pointer::moved(to), craft_ui::testing::pointer::release(to)]);
    roll.fixture.idle(4);
    assert_eq!(take_slices(&roll), [(vec![1, 2, 3], beats(2))], "a move and release in one frame still cut");

    // Escape before the release.
    roll.fixture.drag_hold_at(from, to - from);
    roll.fixture.key(Key::Escape, Modifiers::NONE);
    roll.fixture.release_at(to);
    roll.fixture.idle(4);
    assert!(take_slices(&roll).is_empty(), "Escape cancels the slice");

    // A click on the note above the chord.
    roll.fixture.click_at(at(1.0, 72));
    roll.fixture.idle(4);
    assert_eq!(take_slices(&roll), [(vec![5], beats(1))], "a click cuts the one note under it");
}

/// Production e059b4d (LoopCraft piano.rs `a_slice_released_in_the_lane_cuts_only_visible_pitch_rows`): a Slice drag
/// from the top row released in the level lane under the grid cuts the notes of the rows the grid shows, and none of
/// the rows scrolled out of view below it.
#[trial]
fn a_slice_released_in_the_lane_cuts_only_the_rows_shown_in_the_grid() {
    let notes: Vec<PianoNote> = (0..=72u8).map(|key| PianoNote::new(u64::from(key) + 1, beats(0), beats(4), key)).collect();
    let mut roll = Roll::new(Setup { notes, tool: NoteTool::Slice, levels: true, top: 72.0, ..Setup::default() });
    // The notes with a part are those the grid shows.
    let shown: Vec<u64> =
        (0..=72u64).filter(|index| roll.fixture.part_rect(roll.id(), PartKey::new("note").at(*index)).is_some()).map(|index| index + 1).collect();
    assert!(!shown.is_empty() && shown.len() < 73, "some rows show and some are scrolled out below: {shown:?}");
    let top = roll.note(72);
    let lane = roll.part(PartKey::new("lane"));
    let from = pos2(top.left() + top.width() / 2.0, top.center().y);
    let to = pos2(from.x, lane.center().y);
    roll.fixture.drag_at(from, to - from);
    roll.fixture.idle(4);
    let slices = take_slices(&roll);
    assert_eq!(slices.len(), 1, "one cut: {slices:?}");
    let mut wanted = shown;
    wanted.sort_unstable();
    assert_eq!(slices[0].0, wanted, "the cut takes the rows the grid shows and no hidden one");
}

/// A saved scroll position can become too low when more rows fit in the viewport.
#[trial]
fn restoring_a_low_scroll_position_keeps_the_last_note_against_the_lane() {
    let notes = vec![PianoNote::new(7, beats(1), BEAT, 0)];
    let roll = Roll::new(Setup { notes, gutter: Some(0..=127), levels: true, top: 0.0, ..Setup::default() });
    let grid = roll.part(PartKey::new("grid"));
    let key = roll.fixture.part_rect(roll.id().with("keys"), PartKey::new("key").at(0)).expect("bottom row");
    assert!((roll.note(0).bottom() - grid.bottom()).abs() < 0.5);
    assert!((key.bottom() - grid.bottom()).abs() < 0.5);
    assert!(roll.host.borrow().top > 0.0);
}

/// Both ends of a fitted keyboard remain playable after a resize, including when the ordinary
/// minimum zoom would hide the last pitch. A box ending in the level lane hits no hidden key.
#[trial]
fn fitting_the_keyboard_aligns_end_notes_and_excludes_hidden_rows() {
    let notes = [108, 21, 20, 109].into_iter().map(|key| PianoNote::new(u64::from(key), beats(1), BEAT, key)).collect();
    let mut roll =
        Roll::new(Setup { notes, tool: NoteTool::Select, gutter: Some(21..=108), levels: true, fit_keyboard: true, top: 65.0, ..Setup::default() });
    let previous = roll.note(1);
    roll.fixture.window(vec2(640.0, 360.0)).settle();
    let grid = roll.part(PartKey::new("grid"));
    let (upper, lower) = (roll.note(0), roll.note(1));
    assert!(lower.height() < previous.height(), "the keyboard fits again when the roll shrinks");
    assert!(upper.y_range().contains(grid.top() + grid.height() / 176.0));
    assert!(lower.y_range().contains(grid.bottom() - grid.height() / 176.0));
    {
        let host = roll.host.borrow();
        let gutter = roll.id().with("keys");
        for (index, key, note) in [(0, 108, upper), (1, 21, lower)] {
            let row = roll.fixture.part_rect(gutter, PartKey::new("key").at(key)).expect("the end key is playable");
            assert!(note.y_range().contains(row.center().y));
            assert!(host.note_rows[index].is_some_and(|shown| shown.contains(row.center().y)));
        }
        assert!(host.note_rows[2..].iter().all(Option::is_none), "the pitches just beyond the ends have no target");
        assert_eq!(host.top, 65.0, "fitting preserves the free top");
    }
    let start = lower.left_center() - vec2(lower.width() / 2.0, lower.height());
    let end = pos2(lower.right() + lower.width() / 2.0, roll.part(PartKey::new("lane")).center().y);
    roll.fixture.drag_at(start, end - start);
    assert_eq!(roll.host.borrow().selection, [21]);
}

/// A free-scroll request uses the stored row size and top, while ordinary cursor moves leave them intact.
#[trial]
fn the_wheel_or_a_step_past_an_end_requests_free_rows() {
    let setup = Setup { gutter: Some(21..=61), cursor: true, fit_keyboard: true, own_rows: true, top: 84.0, ..Setup::default() };
    let mut roll = Roll::new(setup.clone());
    let grid = roll.part(PartKey::new("grid"));
    roll.fixture.click_at(grid.center());
    roll.fixture.key(Key::ArrowUp, Modifiers::NONE);
    {
        let host = roll.host.borrow();
        assert_eq!(host.cursor.1, 61);
        assert!(!host.release_keyboard && host.top == setup.top);
    }
    roll.fixture.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(roll.host.borrow().cursor.1, 62);
    assert!(roll.host.borrow().release_keyboard);

    let mut wheel = Roll::new(setup.clone());
    let grid = wheel.part(PartKey::new("grid"));
    wheel.fixture.frame(vec![pointer::moved(grid.center()), pointer::wheel(-12.0)]).settle();
    let host = wheel.host.borrow();
    assert!(host.release_keyboard);
    assert!(host.top < setup.top && host.top > 61.0, "the wheel starts where free scrolling left off");
}

/// A row height above `size.plot.key_row_most`, and less than the grid shows.
const TALL: f32 = 100.0;
/// One below `size.plot.key_row_least`.
const FLAT: f32 = 3.0;

static TALL_LEAST: Adjust<PianoRollStyle> = Adjust::new("test.tall-least", |style, _| style.row_least = TALL);
static FLAT_MOST: Adjust<PianoRollStyle> = Adjust::new("test.flat-most", |style, _| (style.row_least, style.row_most) = (FLAT, FLAT));

/// An app's limit holds the roll's own row height and the zoom's, also where it crosses the other limit.
#[trial]
fn an_adjusted_row_height_limit_holds_the_rows_and_the_zoom() {
    let zoom = |dy| Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, dy),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers { alt: true, ..Modifiers::COMMAND },
        source: egui::MouseWheelSource::Wheel,
    };
    for (look, limit) in [(&TALL_LEAST, TALL), (&FLAT_MOST, FLAT)] {
        let note = PianoNote::new(1, beats(1), BEAT, 60);
        let mut roll = Roll::new(Setup { notes: vec![note], top: 60.0, own_rows: true, look: Some(look), ..Setup::default() });
        let row = roll.host.borrow().note_rows[0].expect("the note's row is in view");
        assert!((row.span() - limit).abs() < 0.5, "{look:?}: a row is {} high, not {limit}", row.span());
        let grid = roll.part(PartKey::new("grid"));
        roll.fixture.frame(vec![pointer::moved(grid.center())]);
        for dy in [120.0, -120.0] {
            roll.fixture.frame(vec![zoom(dy)]).settle();
        }
        let host = roll.host.borrow();
        assert!(host.asked_rows.iter().all(|height| (height - limit).abs() < 0.5), "{look:?}: the zoom asked for {:?}", host.asked_rows);
    }
}
