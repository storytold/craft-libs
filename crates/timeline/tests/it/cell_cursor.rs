//! The cell cursor of a track stack (`TrackStack::cursor`): the arrows step it by cell, by bar and by row under
//! `TimeKeys::Cells`, and Enter reports it on its row.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use craft_host::target::Os;
use craft_timeline::ui::stack::Tracks;
use craft_timeline::ui::{ClipLane, HeaderColumns, TimeKeys, TimelineView, TimelineWords, TrackRow, TrackStack};
use craft_timeline::{ClipInfo, Division, FrameRate, Tick, TimeDivisions, TimeFormat, TimeRange, TimeView, TrackId, TrackInfo, TrackKind};
use craft_ui::contract::{Bind, CollectionEvent, CommandSet, Props as _, ShowCollection as _, ShowContainer as _, Sizing};
use craft_ui::layout_components::Stack;
use craft_ui::runtime::commands::Commands as _;
use craft_ui::runtime::env::{Direction, Env};
use craft_ui::testing::{Fixture, trial};
use egui::{Id, Key, Modifiers, Ui, vec2};

const ROOM: egui::Vec2 = vec2(800.0, 300.0);
const POINTS_PER_SECOND: f64 = 60.0;
const END_SECONDS: f64 = 30.0;
const BEATS_PER_BAR: i64 = 4;
/// The most Tabs the trial presses to bring focus to the stack.
const MOST_TABS: usize = 8;

const BASS: TrackId = TrackId(1);
const DRUMS: TrackId = TrackId(2);
const KEYS: TrackId = TrackId(3);

/// The trial's grid: one-second beats, four to the bar, a line at each bar.
struct Meter;

impl Meter {
    fn beat() -> Tick {
        Tick::from_seconds_f64(1.0)
    }

    fn bar() -> Tick {
        Tick(Self::beat().0 * BEATS_PER_BAR)
    }

    fn cell(t: Tick, step: Tick) -> TimeRange {
        TimeRange::new(Tick(t.0.div_euclid(step.0) * step.0), step)
    }
}

impl TimeDivisions for Meter {
    fn lines(&self, visible: TimeRange, _: f64, _: f32, _: f32) -> Vec<Division> {
        let bar = Self::bar();
        let first = visible.start.0.div_euclid(bar.0);
        let last = visible.end().0.div_euclid(bar.0);
        (first..=last).map(|n| Division::new(Tick(n * bar.0), 0)).collect()
    }

    fn cell_at(&self, t: Tick) -> TimeRange {
        Self::cell(t, Self::beat())
    }

    fn major_at(&self, t: Tick) -> TimeRange {
        Self::cell(t, Self::bar())
    }
}

fn track(id: TrackId, name: &'static str) -> TrackInfo<'static> {
    TrackInfo {
        id,
        kind: TrackKind::Audio,
        name,
        height: None,
        depth: 0,
        label: None,
        locked: None,
        targeted: None,
        sync_lock: None,
        enabled: None,
        muted: Some(false),
        solo: None,
        source_patch: None,
        actions: &[],
        detail: None,
        custom: None,
    }
}

struct Rig {
    fixture: Fixture,
    cursor: Rc<RefCell<(Tick, TrackId)>>,
    /// Each Enter the stack reported: the row and the time.
    activated: Rc<RefCell<Vec<(TrackId, Tick)>>>,
    stack: Rc<Cell<Option<Id>>>,
    /// While set, every frame runs its first pass again.
    rerun: Rc<Cell<bool>>,
    /// How many of the panel's [`PlaylistCommand`]s ran, in a rig that scopes them around the stack.
    commands: Rc<Cell<usize>>,
}

/// A host's playlist commands, scoped around the stack and bound to the cell cursor's own keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "host", scope = "trial.playlist")]
#[non_exhaustive]
pub enum PlaylistCommand {
    #[command(label = "Place", default = "Enter")]
    Place,
    #[command(label = "Insert Here", default = "Insert")]
    InsertHere,
}

/// Three tracks in a time area over [`Meter`] under `TimeKeys::Cells`, the stack's cursor bound, the stack focused.
fn cursor_rig(rtl: bool) -> Rig {
    rig(rtl, false)
}

/// As [`cursor_rig`]; with `scoped`, the time area stands in a panel scope whose [`PlaylistCommand`]s bind Enter and
/// Insert.
fn rig(rtl: bool, scoped: bool) -> Rig {
    let cursor = Rc::new(RefCell::new((Tick::ZERO, DRUMS)));
    let activated = Rc::new(RefCell::new(Vec::new()));
    let stack = Rc::new(Cell::new(None));
    let rerun = Rc::new(Cell::new(false));
    let view = RefCell::new(TimeView::new(Tick::ZERO, POINTS_PER_SECOND));
    let commands = Rc::new(Cell::new(0));
    let (shown_cursor, shown_activated, shown_stack, again, ran) =
        (cursor.clone(), activated.clone(), stack.clone(), rerun.clone(), commands.clone());
    let show = move |ui: &mut Ui| {
        let tracks = [track(BASS, "Bass"), track(DRUMS, "Drums"), track(KEYS, "Keys")];
        let header = HeaderColumns::measure(ui, &tracks, None, 0.0);
        let words = Env::of(ui).words::<TimelineWords>();
        let divisions: Arc<dyn TimeDivisions> = Arc::new(Meter);
        let (mut view, mut cursor) = (view.borrow_mut(), shown_cursor.borrow_mut());
        let shown = TimelineView::new("Time", Bind::bound(&mut *view), TimeFormat::timecode(FrameRate::FPS_24), Tick::from_seconds_f64(END_SECONDS))
            .header_extent(header.extent())
            .divisions(divisions)
            .time_keys(TimeKeys::Cells)
            .show(ui, |ui, _| {
                let source = Tracks::new(&tracks);
                let none: [ClipInfo<'_>; 0] = [];
                let spoken = |at: Tick, track: TrackId| format!("{track:?} at {at:?}");
                TrackStack::new("Tracks", &header, &words).tracks(&tracks).cursor(Bind::bound(&mut *cursor)).cursor_words(&spoken).show_items(
                    ui,
                    &source,
                    &mut |key, icx| {
                        let at = tracks.iter().position(|track| track.id == *key).unwrap_or(0);
                        TrackRow::new(&tracks[at], icx.cells().to_vec(), ClipLane::new(&none), false, false)
                    },
                )
            });
        if let Some(out) = shown.inner {
            shown_stack.set(Some(out.response.id));
            for event in &out.events {
                if let CollectionEvent::Item(track, row) = event
                    && let Some(at) = row.activate_at
                {
                    shown_activated.borrow_mut().push((*track, at));
                }
            }
        }
        if again.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial runs the input pass again");
        }
    };
    let mut fixture = Fixture::new(move |ui| {
        if !scoped {
            show(ui);
            return;
        }
        let room = ui.max_rect();
        Stack::new().sizing(Sizing::Fill).command_scope(<PlaylistCommand as CommandSet>::SCOPE).show_at(ui, room, |ui, cx| {
            while cx.take_command::<PlaylistCommand>().is_some() {
                ran.set(ran.get() + 1);
            }
            show(ui);
        });
    });
    // Linux's word step is Ctrl with the arrow, the coarser move the cursor takes for a bar.
    fixture.os(Os::Linux).room(ROOM);
    if rtl {
        fixture.direction(Direction::Rtl);
    }
    fixture.settle();
    let mut rig = Rig { fixture, cursor, activated, stack, rerun, commands };
    rig.focus();
    rig
}

impl Rig {
    /// Tabs until the stack holds focus.
    fn focus(&mut self) {
        for _ in 0..MOST_TABS {
            if self.fixture.focused_stop().is_some_and(|(id, _)| Some(id) == self.stack.get()) {
                return;
            }
            self.fixture.key(Key::Tab, Modifiers::NONE);
        }
        assert!(self.fixture.focused_stop().is_some_and(|(id, _)| Some(id) == self.stack.get()), "Tab reaches the stack");
    }

    fn at(&self) -> (Tick, TrackId) {
        *self.cursor.borrow()
    }

    fn put(&mut self, at: Tick, row: TrackId) {
        *self.cursor.borrow_mut() = (at, row);
        self.fixture.idle(1);
    }

    fn press(&mut self, key: Key, modifiers: Modifiers) -> (Tick, TrackId) {
        self.fixture.key(key, modifiers);
        self.at()
    }
}

/// The stack's value is the cursor's place in the host's words, and follows the cursor: a script reads where the
/// keyboard stands (production's playlist value "track N, bar B beat b").
#[trial]
fn the_stacks_value_words_the_cell_cursors_place() {
    let mut rig = cursor_rig(false);
    let value = |rig: &Rig| {
        let stack = rig.fixture.node_of(rig.stack.get().expect("the stack is shown")).expect("the stack's node");
        rig.fixture.tree().value_of(stack.node).map(str::to_owned)
    };
    let before = value(&rig).expect("the stack words the cursor's place");
    assert!(before.contains(&format!("{DRUMS:?}")), "the value names the cursor's track: {before}");
    let (_, row) = rig.press(Key::ArrowDown, Modifiers::NONE);
    let after = value(&rig).expect("the stack words the moved cursor");
    assert!(after != before && after.contains(&format!("{row:?}")), "the value follows the cursor: {before} -> {after}");
}

/// The collection's row lead must never take focus away from the cell that Enter will activate.
#[trial]
fn page_and_boundary_moves_keep_focus_on_the_cell_cursor_that_enter_activates() {
    let mut rig = cursor_rig(false);
    let at = Meter::beat();
    rig.put(at, DRUMS);
    let stack = rig.fixture.node_of(rig.stack.get().unwrap()).unwrap().node;
    for (key, target) in [(Key::PageDown, KEYS), (Key::ArrowUp, DRUMS), (Key::PageUp, BASS), (Key::End, KEYS), (Key::Home, BASS)] {
        let cursor = rig.press(key, Modifiers::NONE);
        rig.fixture.settle();
        assert_eq!(rig.fixture.tree().focused_key(), stack, "{key:?} keeps focus on the stack that speaks the cursor");
        assert_eq!(cursor, (at, target), "{key:?} changes the track and preserves the time");
        let value = rig.fixture.tree().value_of(stack).unwrap();
        assert!(value.contains(&format!("{target:?}")), "{key:?} speaks the destination track: {value}");
    }
    rig.press(Key::Enter, Modifiers::NONE);
    assert_eq!(*rig.activated.borrow(), [(BASS, at)]);
}

/// Regression (L-208): the focused stack took Space as its rows' activation, so the app's Space (play) never ran
/// from the playlist. Space reaches the app's command and leaves the cursor and the focus where they were.
#[trial]
fn space_on_the_focused_stack_runs_the_apps_command() {
    use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, Scope};
    use craft_ui::runtime::frame::take_output;
    const PLAY: &str = "trialApp.play";
    let mut rig = cursor_rig(false);
    let binding = Binding::parse("Space").expect("the trial's binding parses");
    let catalog = AppCatalog::new(vec![CommandDef::new(PLAY, "Play", Scope::app()).with_default(binding)], 1).expect("the trial's catalog is taken");
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
    rig.focus();
    let (before, focused) = (rig.at(), rig.fixture.focused_stop());
    let _ = take_output(rig.fixture.ctx());
    rig.fixture.key(Key::Space, Modifiers::NONE);
    rig.fixture.settle();
    let fired = take_output(rig.fixture.ctx()).fired;
    assert!(fired.iter().any(|fired| fired.command.id == PLAY), "Space ran the app's command: {fired:?}");
    assert_eq!((rig.at(), rig.fixture.focused_stop()), (before, focused), "and left the cursor and the focus where they were");
    assert!(rig.activated.borrow().is_empty(), "and activated no row");
}

/// Regression (L-240): the focused stack took Enter and Insert itself, so a panel command bound to them around the
/// stack (LoopCraft's playlist.cursorPlace) never ran. Bound, each runs its command and the stack reports no
/// activation; with nothing bound, Insert reports the cursor on its row as Enter does.
#[trial]
fn enter_and_insert_run_a_panel_command_bound_to_them_and_otherwise_report_the_cursor() {
    let mut scoped = rig(false, true);
    for key in [Key::Enter, Key::Insert] {
        let before = scoped.commands.get();
        scoped.fixture.key(key, Modifiers::NONE);
        scoped.fixture.settle();
        assert!(scoped.commands.get() > before, "{key:?} ran the panel command bound to it");
    }
    assert!(scoped.activated.borrow().is_empty(), "and the stack reported no activation: {:?}", scoped.activated.borrow());
    let mut plain = cursor_rig(false);
    plain.fixture.key(Key::Insert, Modifiers::NONE);
    plain.fixture.settle();
    assert_eq!(plain.activated.borrow().len(), 1, "with no command bound, Insert reports the cursor on its row");
}

/// A step at the exact start of a cell goes to the cell before, not the same one; the word step goes by bar; Up and
/// Down stay inside the rows; Enter reports the cursor on its row; Left and Right swap under right to left; a frame of
/// two passes steps once.
#[trial]
fn the_cell_cursor_steps_by_cell_and_by_bar_and_stays_inside_its_rows() {
    let beat = Meter::beat();
    let inside = Tick(beat.0 + beat.0 / 2);
    let cell = Meter.cell_at(inside);
    let mut rig = cursor_rig(false);
    rig.put(inside, DRUMS);

    let (at, row) = rig.press(Key::ArrowLeft, Modifiers::NONE);
    assert_eq!((at, row), (cell.start, DRUMS), "inside a cell, Left goes to its start");
    let (at, _) = rig.press(Key::ArrowLeft, Modifiers::NONE);
    assert!(at < cell.start, "at a cell's start, Left goes to the cell before, not the same one: {at:?}");
    assert_eq!(at, Meter.cell_at(Tick(cell.start.0 - 1)).start, "to the start of the cell before");
    let (first, _) = rig.press(Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(first, Tick::ZERO, "the first cell stays at zero");

    let (at, _) = rig.press(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(at, Meter.cell_at(first).end(), "Right goes to the next cell");
    // LoopCraft's Ctrl+arrows move by a bar's length, keeping the cursor's place in its bar.
    let (from, bar) = (at, Meter.major_at(at).duration);
    let (at, _) = rig.press(Key::ArrowRight, Modifiers::CTRL);
    assert_eq!(at, Tick(from.0 + bar.0), "the word step goes on by a bar");
    let (at, _) = rig.press(Key::ArrowLeft, Modifiers::CTRL);
    assert_eq!(at, from, "the word step back goes back by a bar");

    assert_eq!(rig.press(Key::ArrowUp, Modifiers::NONE).1, BASS, "Up goes to the row above");
    assert_eq!(rig.press(Key::ArrowUp, Modifiers::NONE).1, BASS, "Up stops at the first row");
    for _ in 0..3 {
        rig.press(Key::ArrowDown, Modifiers::NONE);
    }
    assert_eq!(rig.at().1, KEYS, "Down stops at the last row");

    let (at, row) = rig.at();
    rig.activated.borrow_mut().clear();
    rig.fixture.key(Key::Enter, Modifiers::NONE);
    assert_eq!(rig.activated.borrow().as_slice(), &[(row, at)], "Enter reports the cursor's time on its row");

    rig.rerun.set(true);
    let (before, _) = rig.at();
    let (after, _) = rig.press(Key::ArrowRight, Modifiers::NONE);
    let passes = rig.fixture.passes();
    rig.rerun.set(false);
    assert!(passes > 1, "the key's frames ran two passes");
    assert_eq!(after, Meter.cell_at(before).end(), "a frame of two passes steps once");

    let mut rtl = cursor_rig(true);
    rtl.put(inside, DRUMS);
    let (at, _) = rtl.press(Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(at, cell.end(), "under right to left, Left steps forward in time");
    let (at, _) = rtl.press(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(at, cell.start, "under right to left, Right steps back");
}

/// Regression (K10): each track row filled its whole width in the panel colour, lane included, so the bar lines the
/// time area draws under the rows never showed. A bar line crosses a row's lane, and nothing filled after it covers
/// it there.
#[trial]
fn the_time_areas_bar_lines_show_through_a_track_rows_lane() {
    let mut rig = cursor_rig(false);
    let row = rig.fixture.by_label("Keys").expect("the Keys row").rect;
    let y = row.center().y;
    let shapes = rig.fixture.frame_shapes();
    // The headers take less than a quarter of the room; past them a vertical line across the row is a bar line.
    let lane = ROOM.x / 4.0;
    let (at, x) = shapes
        .iter()
        .enumerate()
        .find_map(|(at, shape)| match shape {
            egui::Shape::LineSegment { points: [a, b], .. } if (a.x - b.x).abs() < 0.01 && a.y.min(b.y) < y && a.y.max(b.y) > y && a.x > lane => {
                Some((at, a.x))
            }
            _ => None,
        })
        .expect("a bar line crosses the row's lane");
    let point = egui::pos2(x, y);
    let covers = |shape: &egui::Shape| match shape {
        egui::Shape::Rect(rect) => rect.fill.a() == u8::MAX && rect.rect.contains(point),
        egui::Shape::Mesh(mesh) if mesh.texture_id == egui::TextureId::default() => {
            let opaque: Vec<egui::Pos2> = mesh.vertices.iter().filter(|vertex| vertex.color.a() == u8::MAX).map(|vertex| vertex.pos).collect();
            !opaque.is_empty() && egui::Rect::from_points(&opaque).contains(point)
        }
        _ => false,
    };
    assert!(!shapes[at + 1..].iter().any(covers), "nothing opaque is filled over the bar line at {point:?} in the row {row:?}");
}
