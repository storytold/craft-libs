//! The name-above track headers (`HeaderLayout::NameAbove`): the rows' two-line and one-line layouts, the rename on
//! the name, and the Alt wheel's height turn.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::{ColumnKey, EditEvent, GESTURE_GAP};
use craft_timeline::ui::stack::{self, TrackEvent, TrackSizes, Tracks};
use craft_timeline::ui::{
    AltWheel, ClipLane, ContextTarget, DragEvent, HeaderColumns, HeaderLayout, TimelineTool, TimelineView, TimelineWords, TrackRow, TrackStack,
    ValueTool,
};
use craft_timeline::{
    ActionId, ClipId, ClipInfo, FrameRate, Tick, TimeFormat, TimeRange, TimeView, TrackAction, TrackId, TrackInfo, TrackKind, ValueLineInfo,
};
use craft_ui::contract::{Bind, CollectionEvent, Props as _, ShowCollection as _, ShowContainer as _};
use craft_ui::runtime::env::Env;
use craft_ui::testing::access::is_control;
use craft_ui::testing::pointer::{moved, secondary, wheel};
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Rect, TouchPhase, Vec2, vec2};

const ROOM: Vec2 = vec2(700.0, 400.0);
/// The headers' least width: it widens the name column, so a tall row's header has room under its name that is not
/// the name.
const HEADER_LEAST: f32 = 360.0;
/// A tall row is this many header lines high: past two, the line the layout splits at.
const TALL_LINES: f32 = 2.5;
/// Rounding slack between rects, in points.
const SLACK: f32 = 0.5;
/// The frames that pass the wheel gesture's gap (`GESTURE_GAP`), at the fixture's 60 frames a second.
const GAP_FRAMES: usize = (GESTURE_GAP * 60.0) as usize + 4;
/// The notches of one turn.
const NOTCHES: usize = 3;
/// A pause long enough that the next click is no double click.
const APART: f64 = 1.0;
/// The time area's scale and length.
const POINTS_PER_SECOND: f64 = 40.0;
const END_SECONDS: f64 = 60.0;

const BASS: TrackId = TrackId(1);
const DRUMS: TrackId = TrackId(2);
const KEYS: TrackId = TrackId(3);
const CLIP: ClipId = ClipId(1);
const CLIP_NAME: &str = "Riff";

const MORE: ActionId = ActionId::new("more");
const ARM: ActionId = ActionId::new("arm");
const MORE_LABEL: &str = "More";
const ARM_LABEL: &str = "Arm";
const MUTE_LABEL: &str = "Mute Track";
static ACTIONS: [TrackAction<'static>; 2] =
    [TrackAction::new(MORE, "more_horizontal", MORE_LABEL), TrackAction::new(ARM, "circle_filled", ARM_LABEL).on(false)];

/// A musical track: a lock and Mute, the host's two buttons, no other switch.
fn musical(id: TrackId, name: &'static str, height: f32, locked: bool) -> TrackInfo<'static> {
    TrackInfo {
        id,
        kind: TrackKind::Audio,
        name,
        height: Some(height),
        depth: 0,
        label: None,
        locked: Some(locked),
        targeted: None,
        sync_lock: None,
        enabled: None,
        muted: Some(false),
        solo: None,
        source_patch: None,
        actions: &ACTIONS,
        detail: None,
        custom: None,
    }
}

/// A shown row: its track, its rect and the rect of each header column.
type SeenRow = (TrackId, Rect, Vec<(ColumnKey, Rect)>);

/// What the stack reported and where it showed its rows.
#[derive(Default)]
struct Seen {
    events: Vec<(TrackId, TrackEvent)>,
    menus: Vec<TrackId>,
    /// The rows whose lane asked for a clip's menu.
    clip_menus: Vec<TrackId>,
    rows: Vec<SeenRow>,
    /// Where the stack sits inside the view.
    stack: Option<Rect>,
}

struct Rig {
    fixture: Fixture,
    seen: Rc<RefCell<Seen>>,
    /// While set, every frame runs its first pass again.
    rerun: Rc<Cell<bool>>,
}

/// Two tall rows, the open Bass and the locked Drums, over the short, locked Keys, under `HeaderLayout::NameAbove`,
/// in a `TimelineView` whose Alt wheel is `alt_wheel`.
fn rows(alt_wheel: AltWheel) -> Rig {
    header_rows(alt_wheel, "Bass", HEADER_LEAST, false)
}

fn header_rows(alt_wheel: AltWheel, name: &'static str, least: f32, leading_action: bool) -> Rig {
    stack_rows(alt_wheel, name, least, leading_action, None)
}

fn stack_rows(alt_wheel: AltWheel, name: &'static str, least: f32, leading_action: bool, preview: Option<Rc<Cell<TrackId>>>) -> Rig {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let rerun = Rc::new(Cell::new(false));
    let view = RefCell::new(TimeView::new(Tick::ZERO, POINTS_PER_SECOND));
    let (shown, again) = (seen.clone(), rerun.clone());
    let mut fixture = Fixture::new(move |ui| {
        let sizes = TrackSizes::of(&Env::of(ui).tokens);
        let tall = sizes.least * TALL_LINES;
        let tracks = [musical(BASS, name, tall, false), musical(DRUMS, "Drums", tall, preview.is_none()), musical(KEYS, "Keys", sizes.least, true)];
        let header = HeaderColumns::measure(ui, &tracks, None, least).for_tracks(&tracks);
        let header = if leading_action { header.first_action_at_start() } else { header };
        let words = Env::of(ui).words::<TimelineWords>();
        let mut view = view.borrow_mut();
        let mut grid = craft_timeline::SnapTargets::new();
        grid.grid(std::sync::Arc::new(super::track_groups::Seconds));
        let held = TimelineView::new("Time", Bind::bound(&mut *view), TimeFormat::timecode(FrameRate::FPS_24), Tick::from_seconds_f64(END_SECONDS))
            .header_extent(header.extent())
            .alt_wheel(alt_wheel)
            .show(ui, |ui, _| {
                let source = Tracks::new(&tracks);
                // Bass holds one clip under a value line drawn by hand, whose surface covers the clip.
                let clips = [ClipInfo {
                    id: CLIP,
                    track: preview.as_ref().map_or(BASS, |track| track.get()),
                    range: TimeRange::from_bounds(Tick::from_seconds_f64(1.0), Tick::from_seconds_f64(5.0)),
                    name: CLIP_NAME,
                    enabled: true,
                    ..Default::default()
                }];
                let points = [(Tick::from_seconds_f64(1.0), 0.2), (Tick::from_seconds_f64(5.0), 0.8)];
                let line = |_: ClipId| Some(ValueLineInfo::new(&points, &[], "volume").name("Volume"));
                TrackStack::new("Tracks", &header, &words).tracks(&tracks).show_items(ui, &source, &mut |key, icx| {
                    let at = tracks.iter().position(|track| track.id == *key).unwrap_or(0);
                    // Keyed as the panel keys its rows, so the row's parts carry `<track key>.<part>` keys.
                    let clips = if *key == clips[0].track { &clips[..] } else { &[] };
                    let lane = ClipLane::new(clips).track(*key).tool(TimelineTool::Selection);
                    let lane = if preview.is_some() { lane.snap(Some(&grid)) } else { lane.line_tool(ValueTool::Draw).lines(&line, None) };
                    TrackRow::new(&tracks[at], icx.cells().to_vec(), lane, false, false)
                        .live_moves(preview.is_some())
                        .automation_key(format!("track.{}", tracks[at].name))
                })
            });
        if let Some(out) = held.inner {
            let mut seen = shown.borrow_mut();
            seen.rows = out.shown.iter().map(|row| (row.key, row.rect, row.cells.clone())).collect();
            seen.stack = Some(out.response.rect);
            for event in out.events {
                match event {
                    CollectionEvent::Item(track, row) => {
                        if matches!(row.context, Some((ContextTarget::Clip(_), ..))) {
                            seen.clip_menus.push(track);
                        }
                        seen.events.push((track, row));
                    }
                    CollectionEvent::ContextMenu(request) => seen.menus.push(request.key),
                    _ => {}
                }
            }
        }
        if again.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial runs the input pass again");
        }
    });
    fixture.root_value(HeaderLayout::NameAbove).room(ROOM).settle();
    Rig { fixture, seen, rerun }
}

impl Rig {
    fn clear(&self) {
        let mut seen = self.seen.borrow_mut();
        seen.events.clear();
        seen.menus.clear();
        seen.clip_menus.clear();
    }

    fn stack(&self) -> Rect {
        self.seen.borrow().stack.expect("the view shows the stack")
    }

    fn row(&self, track: TrackId) -> Rect {
        self.seen.borrow().rows.iter().find(|(key, ..)| *key == track).map(|(_, rect, _)| *rect).unwrap_or_else(|| panic!("{track:?} is shown"))
    }

    fn cell(&self, track: TrackId, column: &ColumnKey) -> Rect {
        let seen = self.seen.borrow();
        let (_, _, cells) = seen.rows.iter().find(|(key, ..)| *key == track).unwrap_or_else(|| panic!("{track:?} is shown"));
        cells.iter().find(|(key, _)| key == column).map(|(_, rect)| *rect).unwrap_or_else(|| panic!("{track:?} has a {column:?} cell"))
    }

    /// The node whose name contains `name` and whose middle lies in `row`.
    fn in_row(&self, name: &str, row: Rect) -> Option<Target> {
        let tree = self.fixture.tree();
        tree.keys()
            .into_iter()
            .filter(|key| tree.name_of(*key).is_some_and(|label| label.contains(name)))
            .filter_map(|key| self.fixture.target(key))
            .find(|target| row.contains(target.center()))
    }

    /// The name part of the track named `track`: the button keyed `<track key>.name`.
    fn name(&self, track: &str) -> Target {
        let tree = self.fixture.tree();
        tree.keys()
            .into_iter()
            .filter(|node| tree.name_of(*node) == Some(track) && tree.key_of(*node).is_some_and(|key| key.ends_with(".name")))
            .find_map(|node| self.fixture.target(node))
            .unwrap_or_else(|| panic!("{track}'s name is a node keyed <track key>.name"))
    }

    /// Whether the latest frame painted a shape that lies inside `area`.
    fn paints_in(&self, area: Rect) -> bool {
        self.fixture.shape_bounds().iter().any(|bounds| bounds.is_positive() && area.expand(SLACK).contains_rect(*bounds))
    }

    fn renamed(&self, track: TrackId) -> bool {
        self.seen.borrow().events.iter().any(|(key, event)| *key == track && event.name_activated)
    }

    fn heights(&self, track: TrackId) -> Vec<DragEvent<f32>> {
        self.seen.borrow().events.iter().filter(|(key, _)| *key == track).filter_map(|(_, event)| event.height.clone()).collect()
    }

    fn height_steps(&self) -> Vec<(TrackId, EditEvent<(f32, bool)>)> {
        let seen = self.seen.borrow();
        seen.events.iter().flat_map(|(key, event)| event.height_steps.iter().map(|step| (*key, step.clone()))).collect()
    }

    fn secondary_click(&mut self, at: Pos2) {
        self.fixture.frame(vec![moved(at)]);
        self.fixture.frame(vec![secondary(at, true)]);
        self.fixture.frame(vec![secondary(at, false)]);
        self.fixture.frame(Vec::new());
    }

    /// One wheel turn of `NOTCHES` line notches up at `at` with `mods` held, one notch a frame, then the pause that
    /// ends the framework's wheel gesture.
    fn turn(&mut self, at: Pos2, mods: Modifiers) {
        let notch = Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: Vec2::Y,
            phase: TouchPhase::Move,
            modifiers: mods,
            source: MouseWheelSource::Wheel,
        };
        self.fixture.hold(mods);
        self.fixture.frame(vec![moved(at)]);
        for _ in 0..NOTCHES {
            self.fixture.frame(vec![notch.clone()]);
        }
        self.fixture.idle(GAP_FRAMES);
        self.fixture.hold(Modifiers::NONE);
        self.fixture.idle(1);
    }
}

/// When the name is wider than the controls below it, changing its type must resize the column and paint the whole name.
#[trial]
fn the_name_role_sizes_the_header_and_the_painted_name_together() {
    use craft_timeline::ui::TrackNameRole;
    use craft_ui::style::TypeRole;

    let name = "Main ensemble and room microphones";
    let mut rig = header_rows(AltWheel::Zoom, name, 0.0, false);
    let widths = |rig: &Rig| {
        let hit = rig.name(name).rect;
        let text = rig.fixture.texts().iter().find(|run| run.text == name && !run.elided).expect("the whole track name");
        assert!(hit.expand(SLACK).contains_rect(text.rect), "the name fits its rename target");
        (hit.width(), text.rect.width())
    };

    let (header, label) = widths(&rig);
    rig.fixture.root_value(TrackNameRole::new(TypeRole::Title)).settle();
    let (larger, title) = widths(&rig);
    assert!(title > label && larger > header, "larger text widens the header");
}

/// A row two lines tall shows its name above its buttons, the lock only while locked, before the buttons, and Mute
/// last; a row shorter than that keeps its name and Mute alone, and its secondary click still asks for the row's menu,
/// where the host offers the rest.
#[trial]
fn a_row_below_two_lines_keeps_its_name_and_mute_only() {
    let mut rig = rows(AltWheel::Zoom);
    let (more_column, arm_column) = (ColumnKey::new(MORE.0), ColumnKey::new(ARM.0));
    for (track, name) in [(BASS, "Bass"), (DRUMS, "Drums")] {
        let row = rig.row(track);
        let title = rig.name(name).rect;
        let more = rig.in_row(MORE_LABEL, row).unwrap_or_else(|| panic!("{name} shows its More button")).rect;
        let arm = rig.in_row(ARM_LABEL, row).unwrap_or_else(|| panic!("{name} shows its Arm button")).rect;
        let mute = rig.in_row(MUTE_LABEL, row).unwrap_or_else(|| panic!("{name} shows Mute")).rect;
        assert!(mute.top() + SLACK >= title.bottom(), "{name} Mute target {mute:?} overlaps its name {title:?}");
        assert!(title.bottom() <= more.top().min(arm.top()) + SLACK, "{name}'s name {title:?} stands above its buttons {more:?} {arm:?}");
        let (more, arm, mute) = (rig.cell(track, &more_column), rig.cell(track, &arm_column), rig.cell(track, &stack::MUTE));
        assert!(more.right() <= arm.left() + SLACK && arm.right() <= mute.left() + SLACK, "{name}: the buttons, then Mute last");
    }
    assert!(rig.cell(DRUMS, &stack::LOCK).right() <= rig.cell(DRUMS, &more_column).left() + SLACK, "the lock stands before the buttons");
    let second_line = |cell: Rect| Rect::from_x_y_ranges(cell.x_range(), cell.center().y..=cell.bottom());
    let lock = rig.in_row("Toggle Track Lock", rig.row(DRUMS)).expect("the locked row exposes its switch");
    assert!(second_line(rig.cell(DRUMS, &stack::LOCK)).expand(SLACK).contains_rect(lock.rect), "the lock target stays on the second line");
    assert!(rig.paints_in(second_line(rig.cell(DRUMS, &stack::LOCK))), "the locked row shows its lock");
    assert!(!rig.paints_in(second_line(rig.cell(BASS, &stack::LOCK))), "an open lock does not show");

    let row = rig.row(KEYS);
    assert!(row.height() < rig.row(BASS).height(), "Keys is the short row: {row:?}");
    assert!(rig.in_row(MORE_LABEL, row).is_none() && rig.in_row(ARM_LABEL, row).is_none(), "the short row shows no button");
    assert!(!rig.paints_in(rig.cell(KEYS, &stack::LOCK)), "the short row hides its lock, locked as it is");
    let title = rig.name("Keys").rect;
    let mute = rig.in_row(MUTE_LABEL, row).expect("the short row keeps Mute").rect;
    assert!(row.expand(SLACK).contains_rect(title), "the short row keeps its name {title:?} in {row:?}");
    assert!(title.right() <= mute.left() + SLACK, "the name {title:?} comes before Mute {mute:?}");

    rig.clear();
    rig.secondary_click(title.center());
    assert_eq!(rig.seen.borrow().menus, vec![KEYS], "a secondary click on the short row's header asks for its menu");
}

/// One secondary click asks for one menu: over a clip's body under its value line's surface, which leaves the secondary
/// click to the clip, it is the clip's and not the row's.
#[trial]
fn a_secondary_click_through_a_clips_value_line_asks_for_the_clips_menu_only() {
    let mut rig = rows(AltWheel::Zoom);
    let clip = rig.fixture.by_label(CLIP_NAME).expect("the clip").rect;
    rig.clear();
    rig.secondary_click(clip.center());
    let asked = (rig.seen.borrow().clip_menus.clone(), rig.seen.borrow().menus.clone());
    assert_eq!(asked, (vec![BASS], Vec::new()), "the rows asked for a clip's menu, then for their own");
}

/// A click on a row's colour strip asks for the label menu with the strip's rect, for the host to hang the menu from:
/// the rect holds the click and lies in the row.
#[trial]
fn a_click_on_the_colour_strip_reports_the_strips_rect() {
    let mut rig = rows(AltWheel::Zoom);
    let tree = rig.fixture.tree();
    let strip = tree.find_key("track.Bass.color");
    let strip = rig.fixture.target(*strip.first().expect("Bass's colour strip is a node keyed <track key>.color")).expect("its target");
    rig.clear();
    rig.fixture.click(&strip);
    let reported: Vec<Rect> = rig.seen.borrow().events.iter().filter(|(key, _)| *key == BASS).filter_map(|(_, event)| event.label_menu).collect();
    let rect = *reported.first().expect("the click asks for the label menu");
    assert!(rect.contains(strip.center()) && rig.row(BASS).expand(SLACK).contains_rect(rect), "the strip's rect {rect:?} holds the click");
}

/// Every control of a track's header says what it does (L-196): the switch cells the collection reports, the host's
/// buttons, the name and the colour strip each carry a hint, so an agent reading the tree finds each explained.
#[trial]
fn every_control_of_a_tracks_header_is_hinted() {
    let rig = rows(AltWheel::Zoom);
    let tree = rig.fixture.tree();
    let parts: Vec<(String, bool)> = tree
        .keys()
        .into_iter()
        .filter(|node| is_control(tree, *node))
        .filter_map(|node| Some((tree.key_of(node)?.to_owned(), tree.hinted(node))))
        .filter(|(key, _)| key.strip_prefix("track.Bass.").is_some())
        .collect();
    assert!(parts.iter().any(|(key, _)| key.ends_with(".mute")), "Bass's Mute cell is a keyed control: {parts:?}");
    let bare: Vec<&str> = parts.iter().filter(|(_, hinted)| !hinted).map(|(key, _)| key.as_str()).collect();
    assert!(bare.is_empty(), "controls without a hint: {bare:?}");
}

/// A double click or Enter on the name asks for a rename and leaves the height; a single click asks for neither; a
/// double click on the header outside the name still toggles the height.
#[trial]
fn a_double_click_on_the_name_renames_and_leaves_the_height() {
    let mut rig = rows(AltWheel::Zoom);
    let title = rig.name("Bass");

    rig.clear();
    rig.fixture.click(&title);
    assert!(!rig.renamed(BASS), "a single click on the name asks for no rename");
    assert!(rig.heights(BASS).is_empty(), "a single click on the name leaves the height");

    rig.fixture.advance(APART);
    rig.clear();
    rig.fixture.key(Key::Enter, Modifiers::NONE);
    assert!(rig.renamed(BASS), "Enter on the focused name asks for a rename");
    assert!(rig.heights(BASS).is_empty(), "Enter on the name leaves the height");

    rig.fixture.advance(APART);
    rig.clear();
    rig.fixture.click(&title).click(&title);
    assert!(rig.renamed(BASS), "a double click on the name asks for a rename");
    assert!(rig.heights(BASS).is_empty(), "a double click on the name leaves the height: {:?}", rig.heights(BASS));

    // Under the name, in the name column: the header's own place, above the bottom edge's grab.
    let column = rig.cell(BASS, &stack::NAME);
    let rest = Pos2::new(column.center().x, column.center().y + (column.bottom() - column.center().y) * 0.4);
    assert!(!title.rect.contains(rest), "{rest:?} lies off the name {:?}", title.rect);
    rig.fixture.advance(APART);
    rig.clear();
    rig.fixture.click_at(rest).click_at(rest);
    assert!(!rig.renamed(BASS), "a double click off the name asks for no rename");
    assert!(
        rig.heights(BASS).iter().any(|event| matches!(event, DragEvent::Set(_))),
        "a double click on the rest of the header toggles the height: {:?}",
        rig.heights(BASS)
    );
}

/// Under `AltWheel::Pane` one Alt+wheel turn over a row is one height gesture under one `GestureId`: `Begin`,
/// `Update`s with the turn's total so far and one `Commit` when the framework's wheel gesture ends, also when its
/// frames run two passes; the next turn is a new gesture with its own id. Under `AltWheel::Zoom` the rows report
/// nothing.
#[trial]
fn one_alt_wheel_turn_is_one_height_gesture() {
    let mut rig = rows(AltWheel::Pane);
    let at = rig.cell(BASS, &stack::NAME).center();
    rig.clear();
    rig.rerun.set(true);
    rig.turn(at, Modifiers::ALT);
    rig.rerun.set(false);
    let steps = rig.height_steps();
    assert!(steps.iter().all(|(track, _)| *track == BASS), "only the row under the pointer turns: {steps:?}");
    let steps: Vec<EditEvent<(f32, bool)>> = steps.into_iter().map(|(_, step)| step).collect();
    let begins = steps.iter().filter(|step| matches!(step, EditEvent::Begin { .. })).count();
    let commits = steps.iter().filter(|step| matches!(step, EditEvent::Commit { .. })).count();
    assert_eq!((begins, commits), (1, 1), "one turn is one gesture: {steps:?}");
    let (Some(EditEvent::Begin { id, .. }), Some(EditEvent::Commit { after: total, .. })) = (steps.first(), steps.last()) else {
        panic!("the turn begins first and commits last: {steps:?}")
    };
    assert!(steps.iter().all(|step| step.id() == Some(*id)), "every event of the turn carries its id: {steps:?}");
    let updates: Vec<f32> =
        steps.iter().filter_map(|step| if let EditEvent::Update { value: (n, _), .. } = step { Some(*n) } else { None }).collect();
    assert!(updates.first().is_some_and(|first| *first > 0.0), "a turn up counts up from its first notch: {updates:?}");
    assert!(updates.windows(2).all(|pair| pair[1] > pair[0]), "each update carries the turn so far, growing: {updates:?}");
    assert_eq!(updates.last().copied(), Some(total.0), "the commit carries the whole turn");
    assert!(!total.1, "a turn without Shift is for its own row");

    rig.clear();
    rig.turn(at, Modifiers::ALT);
    let next = rig.height_steps();
    assert!(
        !next.is_empty() && next.iter().all(|(_, step)| step.id().is_some_and(|next| next != *id)),
        "the next turn is a gesture of its own: {id:?} then {next:?}"
    );

    let mut rig = rows(AltWheel::Zoom);
    let at = rig.cell(BASS, &stack::NAME).center();
    rig.clear();
    rig.turn(at, Modifiers::ALT);
    assert!(rig.height_steps().is_empty(), "under Zoom the rows leave the Alt wheel: {:?}", rig.height_steps());
}

/// Under `AltWheel::Pane` a row takes only the Alt wheel: the plain wheel over it still scrolls the stack.
#[trial]
fn a_plain_wheel_over_a_pane_row_still_scrolls_the_stack() {
    let mut rig = rows(AltWheel::Pane);
    // The view's own bands keep their room; the stack keeps one row's.
    let chrome = ROOM.y - rig.stack().height();
    let short = vec2(ROOM.x, chrome + rig.row(BASS).height());
    rig.fixture.room(short).settle();
    let before = rig.row(BASS);
    let over = before.intersect(rig.stack()).center();
    rig.clear();
    rig.fixture.frame(vec![moved(over)]);
    rig.fixture.frame(vec![wheel(-before.height())]);
    rig.fixture.idle(GAP_FRAMES);
    assert!(rig.height_steps().is_empty(), "the plain wheel is no height turn: {:?}", rig.height_steps());
    let after = rig.seen.borrow().rows.iter().find(|(key, ..)| *key == BASS).map(|(_, rect, _)| *rect);
    assert!(after.is_none_or(|after| after.top() < before.top()), "the stack scrolled down: {before:?} to {after:?}");
}

#[trial]
fn a_leading_track_menu_leaves_the_arm_switch_and_lane_in_place() {
    let normal = rows(AltWheel::Zoom);
    let mut split = header_rows(AltWheel::Zoom, "Bass", HEADER_LEAST, true);
    for (track, name) in [(BASS, "Bass"), (DRUMS, "Drums")] {
        let row = split.row(track);
        let button = split.in_row(MORE_LABEL, row).expect("the tall row shows its menu").rect;
        let title = split.name(name).rect;
        assert_eq!(title, normal.name(name).rect);
        assert!(button.top() + SLACK >= title.bottom());
        assert!(button.right() <= split.cell(track, &stack::LOCK).left() + SLACK);
        assert_eq!(
            split.in_row(ARM_LABEL, row).expect("Arm beside the leading menu").rect,
            normal.in_row(ARM_LABEL, normal.row(track)).expect("Arm in the default layout").rect
        );
        assert_eq!(split.cell(track, &stack::LANE), normal.cell(track, &stack::LANE));
        split.clear();
        split.fixture.click_at(button.center()).settle();
        assert!(split.seen.borrow().events.iter().any(|(id, event)| *id == track && matches!(event.action, Some((MORE, _, false)))));
    }
    assert!(split.in_row(MORE_LABEL, split.row(KEYS)).is_none());
}

/// Even a purely vertical drag remains one gesture on the source row when the host previews
/// its clip on another row. Only the destination has an accessible clip during that preview.
#[trial]
fn a_live_move_keeps_the_source_press_while_its_clip_is_on_another_row() {
    let preview = Rc::new(Cell::new(BASS));
    let mut rig = stack_rows(AltWheel::Zoom, "Bass", HEADER_LEAST, false, Some(preview.clone()));
    let from = rig.fixture.by_label(CLIP_NAME).expect("the clip").center();
    let mut to = from;
    to.y = rig.row(DRUMS).center().y;
    rig.fixture.drag_hold_at(from, to - from);
    let gesture = rig
        .seen
        .borrow()
        .events
        .iter()
        .filter(|(track, _)| *track == BASS)
        .flat_map(|(_, row)| row.clip.iter())
        .find_map(EditEvent::id)
        .expect("a move began");
    rig.clear();
    preview.set(DRUMS);
    to.y = rig.row(KEYS).center().y;
    rig.fixture.frame(vec![moved(to)]);
    assert!(rig.in_row(CLIP_NAME, rig.row(BASS)).is_none());
    assert!(rig.in_row(CLIP_NAME, rig.row(DRUMS)).is_some());
    assert!(rig.seen.borrow().events.iter().any(|(track, row)| *track == BASS
        && row.pointer.is_some_and(|at| (at.y - to.y).abs() < SLACK)
        && row.clip.iter().any(|step| matches!(step, EditEvent::Update {id, ..} if *id == gesture))));
    rig.clear();
    rig.fixture.release_at(to);
    assert!(
        rig.seen
            .borrow()
            .events
            .iter()
            .any(|(track, row)| *track == BASS && row.clip.iter().any(|step| matches!(step, EditEvent::Commit {id, ..} if *id == gesture)))
    );
}

/// The first diagonal motion and button-up can each be the only sample at a new time and track.
#[trial]
fn a_live_move_uses_the_horizontal_motion_at_drag_start_and_release() {
    use craft_timeline::ClipEdit;
    use craft_ui::testing::pointer::press;

    let preview = Rc::new(Cell::new(BASS));
    let mut rig = stack_rows(AltWheel::Zoom, "Bass", HEADER_LEAST, false, Some(preview.clone()));
    let from = rig.fixture.by_label(CLIP_NAME).expect("the clip").center();
    // Just past halfway to the next second, but less than half a frame past it.
    // Rounding to a frame first would send the pointer back to the previous cell.
    let to = Pos2::new(from.x + POINTS_PER_SECOND as f32 * 0.51, rig.row(DRUMS).center().y);
    rig.fixture.frame(vec![moved(from)]).frame(vec![press(from)]).frame(vec![moved(to)]);
    let first = rig
        .seen
        .borrow()
        .events
        .iter()
        .flat_map(|(_, row)| row.clip.iter())
        .find_map(|step| match step {
            EditEvent::Update { value: ClipEdit::Move { delta, .. }, .. } => Some(*delta),
            _ => None,
        })
        .expect("the first held position");
    assert!(first > Tick::ZERO);
    rig.clear();
    preview.set(DRUMS);
    rig.fixture.release_at(to + vec2(POINTS_PER_SECOND as f32, 0.0));
    assert!(
        rig.seen
            .borrow()
            .events
            .iter()
            .flat_map(|(_, row)| row.clip.iter())
            .any(|step| matches!(step, EditEvent::Commit { after: ClipEdit::Move { delta, .. }, .. } if *delta > first))
    );
}

/// A track's name is one node keyed `<track key>.name`, above the switches and in a column of its own.
#[trial]
fn a_tracks_name_is_keyed_under_its_track() {
    let mut rig = rows(AltWheel::Pane);
    for layout in [HeaderLayout::NameAbove, HeaderLayout::Columns, HeaderLayout::LabelTarget] {
        rig.fixture.root_value(layout).settle();
        let tree = rig.fixture.tree();
        for track in ["Bass", "Drums", "Keys"] {
            let nodes = tree.find_key(&format!("track.{track}.name"));
            assert_eq!(nodes.len(), 1, "{layout:?}, {track}: one node");
            assert_eq!(tree.name_of(nodes[0]), Some(track), "{layout:?}");
        }
    }
}
