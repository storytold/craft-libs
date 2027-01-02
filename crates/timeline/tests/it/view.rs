//! The time area: a jump of the playhead while stopped reveals it, zooming out stops where the whole span shows by
//! every route, the wheel option swaps what the plain and the Cmd/Ctrl wheel scroll, the bar's thumb ends zoom, and a
//! bar drag past an end and back shows at each x what it showed there before.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_timeline::ui::{AltWheel, TimelineLook, TimelineView, WheelScroll};
use craft_timeline::{FollowMode, FrameRate, Tick, TimeFormat, TimeView};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, CommandSet, Props as _, Scroll, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout_components::Stack;
use craft_ui::runtime::commands::Commands as _;
use craft_ui::runtime::focus::{FocusTarget, request};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{CursorIcon, Event, Id, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Rect, TouchPhase, Vec2, pos2, vec2};

/// The view's name, unique in the tree.
const AREA: &str = "Timeline area";
/// The bar's name (`TimelineWords::scroll_time`).
const BAR: &str = "Time scroll bar";
/// Rows in the scrolling pane, more than its room holds.
const ROWS: usize = 30;

/// What a rig shows.
#[derive(Clone, Copy)]
struct Setup {
    end: Tick,
    points_per_second: f64,
    wheel: WheelScroll,
    modifier_zooms: bool,
    alt_wheel: AltWheel,
    zoom_limit: u32,
    /// A scrolling pane of buttons over the top half of the time area.
    pane: bool,
    room: Vec2,
}

impl Setup {
    fn new(end_seconds: f64, points_per_second: f64) -> Self {
        Setup {
            end: Tick::from_seconds_f64(end_seconds),
            points_per_second,
            wheel: WheelScroll::Tracks,
            modifier_zooms: false,
            alt_wheel: AltWheel::Zoom,
            zoom_limit: 0,
            pane: false,
            room: vec2(600.0, 200.0),
        }
    }
}

/// A full view bound to `view`, following `playhead` while stopped, its id kept from the last pass.
struct Rig {
    fixture: Fixture,
    view: Rc<RefCell<TimeView>>,
    playhead: Rc<Cell<Tick>>,
    id: Rc<Cell<Option<Id>>>,
}

fn rig(setup: Setup) -> Rig {
    let view = Rc::new(RefCell::new(TimeView::new(Tick::ZERO, setup.points_per_second)));
    let playhead = Rc::new(Cell::new(Tick::ZERO));
    let id = Rc::new(Cell::new(None));
    let (shown, at, seen) = (view.clone(), playhead.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut view = shown.borrow_mut();
        let room = ui.max_rect();
        let pane = Rect::from_min_size(room.min, vec2(room.width(), room.height() / 2.0));
        let format = TimeFormat::timecode(FrameRate::FPS_30);
        let out = TimelineView::new(AREA, Bind::bound(&mut *view), format, setup.end)
            .automation_key("time")
            .track_key("timeline.tracks")
            .wheel_scroll(setup.wheel)
            .modifier_zooms(setup.modifier_zooms)
            .alt_wheel(setup.alt_wheel)
            .zoom_limit(setup.zoom_limit)
            .follow(FollowMode::Page, false, at.get())
            .show(ui, |ui, _| {
                if setup.pane {
                    Stack::new().scroll(Scroll::vertical()).id_salt("pane").show_at(ui, pane, |ui, _| {
                        for row in 0..ROWS {
                            Button::new(format!("Row {row}")).show(ui);
                        }
                    });
                }
            });
        seen.set(Some(out.output.view.response.id));
    });
    fixture.room(setup.room);
    fixture.settle();
    Rig { fixture, view, playhead, id }
}

#[trial]
fn a_keyed_view_names_its_time_area_above_its_scroll_bar() {
    let rig = rig(Setup::new(60.0, 40.0));
    let tree = rig.fixture.tree();
    let (tracks, bar) = (tree.find_key("timeline.tracks"), tree.find_key("time.scrollBar"));
    assert_eq!((tracks.len(), bar.len()), (1, 1), "the time area takes the host's key, the bar its part key");
    let (tracks, bar) = (tree.bounds_of(tracks[0]).expect("tracks bounds"), tree.bounds_of(bar[0]).expect("bar bounds"));
    assert!(tracks.bottom() <= bar.top(), "the time area ({tracks:?}) stands above the bar ({bar:?})");
}

/// Assistive technology sets the bar's number, the start of the time in view, and the zoom stays.
#[trial]
fn a_set_value_request_on_the_time_scroll_bar_scrolls_the_view() {
    let mut rig = rig(Setup::new(60.0, 40.0));
    let bar = rig.fixture.by_label(BAR).expect("the bar is shown");
    let most = *rig.fixture.tree().numeric_of(bar.node).expect("the bar has a range").range.end();
    for (asked, expected) in [(12.0, 12.0), (-4.0, 0.0), (most * 2.0, most)] {
        rig.fixture.access(AccessActionKind::SetValue(asked), &bar).settle();
        let view = *rig.view.borrow();
        assert!((view.start.seconds() - expected).abs() < 1e-3, "{asked}: {} s, expected {expected} s", view.start.seconds());
        assert_eq!(view.points_per_second, 40.0);
    }
    let before = *rig.view.borrow();
    let shown = rig.fixture.tree().numeric_of(bar.node).and_then(|number| number.value).expect("the bar has a position");
    rig.fixture.access(AccessActionKind::SetValue(shown), &bar).settle();
    assert_eq!(*rig.view.borrow(), before);
}

#[trial]
fn a_request_on_a_scroll_bar_that_leaves_the_view_is_dropped() {
    let view = Rc::new(RefCell::new(TimeView::new(Tick::ZERO, 40.0)));
    let bar = Rc::new(Cell::new(true));
    let (shown, show_bar) = (view.clone(), bar.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut view = shown.borrow_mut();
        let timeline = TimelineView::new(AREA, Bind::bound(&mut *view), TimeFormat::timecode(FrameRate::FPS_30), Tick::from_seconds_f64(60.0));
        let timeline = if show_bar.get() { timeline } else { timeline.strip() };
        timeline.show(ui, |_, _| {});
    });
    fixture.room(vec2(600.0, 200.0)).settle();
    let target = fixture.by_label(BAR).expect("the bar is shown");
    let before = *view.borrow();
    bar.set(false);
    fixture.access(AccessActionKind::SetValue(12.0), &target).settle();
    assert!(fixture.by_label(BAR).is_none());
    assert_eq!(*view.borrow(), before);
}

/// The end of the shortest thumb with grips zooms, also past the length a thumb without grips would have.
#[trial]
fn the_last_grip_of_the_shortest_zoom_thumb_zooms() {
    let mut rig = rig(Setup::new(600.0, 400.0));
    rig.fixture.root_value(craft_timeline::ui::TimelineLook::Video).root_value(craft_ui::style::ZoomEnds::Grips).settle();
    let (bar, before) = (rig.bar(), rig.shown());
    // The view stands at the start, and a thumb with grips is at least two and a half times as long as it is thick.
    let grip = pos2(bar.left() + 2.25 * bar.height(), bar.center().y);
    rig.fixture.drag_hold_at(grip, vec2(60.0, 0.0));
    let after = rig.shown();
    assert!(after.points_per_second < before.points_per_second, "the drag zooms out: {before:?} to {after:?}");
    rig.fixture.release_at(grip);
}

/// With bar keys the bar's track takes the host's whole key in place of its part key, and its thumb is its own node
/// inside the track, narrower than it while only part of the sequence shows.
#[trial]
fn bar_keys_name_the_bars_track_and_its_thumb_inside_it() {
    let view = Rc::new(RefCell::new(TimeView::new(Tick::ZERO, 40.0)));
    let shown = view.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut view = shown.borrow_mut();
        let _ = TimelineView::new(AREA, Bind::bound(&mut *view), TimeFormat::timecode(FrameRate::FPS_30), seconds(60.0))
            .automation_key("program")
            .bar_keys("program.zoomBar", "program.zoomBar.track")
            .show(ui, |_, _| {});
    });
    fixture.room(vec2(600.0, 200.0)).settle();
    let tree = fixture.tree();
    let (thumb, track) = (tree.find_key("program.zoomBar"), tree.find_key("program.zoomBar.track"));
    assert_eq!((thumb.len(), track.len()), (1, 1), "each key names one node");
    assert!(tree.find_key("program.scrollBar").is_empty(), "the track's part key gives way to the host's");
    let (thumb, track) = (tree.bounds_of(thumb[0]).expect("thumb bounds"), tree.bounds_of(track[0]).expect("track bounds"));
    assert!(track.expand(0.5).contains_rect(thumb), "the thumb ({thumb:?}) lies in the track ({track:?})");
    assert!(thumb.width() < track.width(), "a part of the sequence in view gives a thumb narrower than the track");
}

/// A held view keeps the axis it showed at a press in its time area while the host rebinds another view, and takes
/// the bound view again at the release; a following view takes the host's view at once.
#[trial]
fn a_held_view_keeps_its_press_time_axis_until_the_release() {
    for hold in [craft_timeline::ui::PressView::Held, craft_timeline::ui::PressView::Follow] {
        let zoom = Rc::new(Cell::new(80.0));
        let bound = zoom.clone();
        let mut fixture = Fixture::new(move |ui| {
            let clip = |id, start: f64, end: f64, name| craft_timeline::ClipInfo {
                id: craft_timeline::ClipId(id),
                track: craft_timeline::TrackId(1),
                range: craft_timeline::TimeRange::from_bounds(seconds(start), seconds(end)),
                name,
                label: None,
                enabled: true,
                source: None,
                ..Default::default()
            };
            let clips = [clip(1, 0.5, 1.5, "Dragged"), clip(2, 2.0, 3.0, "Other")];
            let view = Bind::given(TimeView::new(Tick::ZERO, bound.get()));
            TimelineView::new(AREA, view, TimeFormat::timecode(FrameRate::FPS_30), seconds(20.0)).strip().press_view(hold).show(ui, |ui, _| {
                let _ = craft_timeline::ui::ClipLane::new(&clips).tool(craft_timeline::ui::TimelineTool::Selection).show(ui);
            });
        });
        fixture.room(vec2(900.0, 160.0)).settle();
        let other = |fixture: &Fixture| fixture.by_label("Other").expect("the other clip").rect;
        let before = other(&fixture);
        let dragged = fixture.by_label("Dragged").expect("the dragged clip").rect.center();
        fixture.drag_hold_at(dragged, vec2(12.0, 0.0));
        zoom.set(160.0);
        fixture.idle(3);
        let during = other(&fixture);
        fixture.release_at(dragged + vec2(12.0, 0.0)).settle();
        let after = other(&fixture);
        match hold {
            craft_timeline::ui::PressView::Held => assert_eq!(during, before, "the held axis keeps still under the drag"),
            _ => assert!(during.width() > before.width(), "a following view takes the host's zoom at once"),
        }
        assert!(after.width() > before.width(), "{hold:?}: after the release the view shows the host's zoom");
    }
}

impl Rig {
    fn area(&self) -> Rect {
        self.fixture.by_label(AREA).expect("the time area").rect
    }

    fn bar(&self) -> Rect {
        self.fixture.by_label(BAR).expect("the time bar").rect
    }

    fn shown(&self) -> TimeView {
        *self.view.borrow()
    }

    /// The seconds in view, from the start to the end edge.
    fn seconds_shown(&self) -> std::ops::Range<f64> {
        let view = self.shown();
        let start = view.start.seconds();
        start..start + f64::from(self.area().width()) / view.points_per_second
    }

    /// Moves the playhead to `seconds` and lets the view run.
    fn jump(&mut self, to: Tick) {
        self.playhead.set(to);
        self.fixture.settle();
    }

    /// One wheel turn of `dy` points at `at` with `modifiers` held, then a pause that ends the gesture and the ease.
    fn turn(&mut self, at: Pos2, dy: f32, modifiers: Modifiers) {
        let turn = Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: Vec2::Y * dy,
            phase: TouchPhase::Move,
            modifiers,
            source: MouseWheelSource::Wheel,
        };
        self.fixture.hold(modifiers);
        self.fixture.frame(vec![pointer::moved(at)]);
        self.fixture.frame(vec![turn]);
        self.fixture.hold(Modifiers::NONE);
        self.fixture.idle(60);
    }

    /// The top of the pane's row `row`, `None` when the pane does not show it.
    fn row_top(&self, row: usize) -> Option<f32> {
        self.fixture.by_label(&format!("Row {row}")).map(|row| row.rect.top())
    }
}

fn seconds(at: f64) -> Tick {
    Tick::from_seconds_f64(at)
}

/// A view whose `follow` has no playhead follows none: playing, a view the playhead would page on keeps its start; and
/// its ruler with `hide_playhead` has no head to grab, where one with a playhead does.
#[trial]
fn a_view_with_no_playhead_follows_none_and_its_ruler_shows_no_head() {
    use craft_timeline::ui::{RulerLook, TimelineRuler};
    for playhead in [Some(seconds(50.0)), None] {
        let view = Rc::new(RefCell::new(TimeView::new(Tick::ZERO, 40.0)));
        let shown = view.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut view = shown.borrow_mut();
            let mut at = playhead.unwrap_or(Tick::ZERO);
            TimelineView::new(AREA, Bind::bound(&mut *view), TimeFormat::timecode(FrameRate::FPS_30), seconds(120.0))
                .strip()
                .follow(FollowMode::Page, true, playhead)
                .show(ui, |ui, _| {
                    // The monitor look's head is a part of its own, over In and Out marks that span the sequence.
                    TimelineRuler::new("Ruler", Bind::bound(&mut at))
                        .look(RulerLook::Monitor)
                        .in_out((Some(Tick::ZERO), Some(seconds(110.0))))
                        .playhead_key("ruler.head")
                        .hide_playhead(playhead.is_none())
                        .show(ui);
                });
        });
        fixture.room(vec2(600.0, 80.0)).settle();
        let start = view.borrow().start;
        let heads = fixture.tree().find_key("ruler.head").len();
        match playhead {
            Some(_) => assert!(start > Tick::ZERO && heads == 1, "premise: a playhead past the view pages it ({start:?}) and has a head"),
            None => assert!(start == Tick::ZERO && heads == 0, "no playhead: the view keeps its start ({start:?}) and the ruler has no head"),
        }
    }
}

/// Two zooms that are the same to rounding.
fn same_zoom(a: f64, b: f64) -> bool {
    (a - b).abs() <= a.abs().max(b.abs()) * 1e-6
}

#[trial]
fn a_jump_while_stopped_brings_the_playhead_into_view_and_a_hostile_time_moves_nothing() {
    let mut rig = rig(Setup::new(120.0, 40.0));
    let first = rig.shown();
    let shown = rig.seconds_shown();
    let inside = seconds((shown.start + shown.end) / 3.0);
    rig.jump(inside);
    assert_eq!(rig.shown().start, first.start, "a jump to a time in view leaves the view");

    let far = seconds(shown.end + 45.0);
    rig.jump(far);
    let revealed = rig.seconds_shown();
    assert_ne!(rig.shown().start, first.start, "a jump out of view moves the view");
    assert!(revealed.contains(&far.seconds()), "the playhead at {} s is in view: {revealed:?}", far.seconds());

    let kept = rig.shown();
    for hostile in [f64::INFINITY, f64::NEG_INFINITY] {
        rig.jump(Tick::from_seconds_f64(hostile));
        assert_eq!(rig.shown(), kept, "a playhead at {hostile} s moves nothing");
    }
}

#[trial]
fn zooming_out_stops_where_the_whole_span_is_in_view() {
    const STEPS: usize = 30;
    const TWELVE_HOURS: f64 = 12.0 * 3600.0;
    // Wide enough that the twelve hours fit above the least zoom.
    let room = vec2(3000.0, 200.0);
    for end_seconds in [60.0, TWELVE_HOURS] {
        let setup = Setup { room, ..Setup::new(end_seconds, 40.0) };
        let end = setup.end;
        let mut stops = Vec::new();

        let mut wheel = rig(setup);
        let at = wheel.area().center();
        for _ in 0..STEPS {
            wheel.turn(at, -50.0, Modifiers::ALT);
        }
        stops.push(("Alt+wheel", wheel.shown().points_per_second));

        let mut pinch = rig(setup);
        let at = pinch.area().center();
        pinch.fixture.frame(vec![pointer::moved(at)]);
        for _ in 0..STEPS {
            pinch.fixture.frame(vec![Event::Zoom(0.5)]);
        }
        pinch.fixture.idle(60);
        stops.push(("pinch", pinch.shown().points_per_second));

        let mut keys = rig(setup);
        request(keys.fixture.ctx(), FocusTarget::Id(keys.id.get().expect("the view ran")));
        keys.fixture.settle();
        for _ in 0..STEPS {
            keys.fixture.key(Key::Minus, Modifiers::NONE);
        }
        keys.fixture.idle(60);
        stops.push(("Zoom Out", keys.shown().points_per_second));

        // The Zoom tool's call.
        let width = keys.area().width();
        let mut direct = TimeView::new(Tick::ZERO, 40.0);
        for _ in 0..STEPS {
            direct.zoom_about_within(0.5, Tick::ZERO, width, end);
        }
        stops.push(("zoom_about", direct.points_per_second));

        let (_, first) = stops[0];
        for (route, zoom) in &stops {
            assert!(same_zoom(*zoom, first), "{route} stops at {zoom} points a second, as the others at {first} ({stops:?})");
            assert!(f64::from(width) / zoom >= end.seconds(), "{route}: the whole {} s fit {width} points at {zoom}", end.seconds());
            assert!(*zoom < 40.0, "{route} zoomed out");
        }
        if end_seconds == TWELVE_HOURS {
            assert!(first > TimeView::MIN_ZOOM, "twelve hours stop above the least zoom of all: {first}");
        }
    }
}

#[trial]
fn a_sample_editor_can_wheel_past_the_usual_ceiling_and_back_without_losing_the_anchor() {
    let rate = 48_000;
    let mut editor = rig(Setup { zoom_limit: rate * 2, ..Setup::new(1.0, TimeView::MAX_ZOOM) });
    let area = editor.area();
    let at = area.center();
    let anchor = editor.shown().time_at(at.x, area.left());
    for _ in 0..4 {
        editor.turn(at, 120.0, Modifiers::ALT);
    }
    let fine = editor.shown();
    assert!(fine.points_per_second > f64::from(rate) && fine.points_per_second <= f64::from(rate * 2));
    assert!((fine.x_of(anchor, area.left()) - at.x).abs() < 1.0);
    editor.turn(at, -12.0, Modifiers::ALT);
    let back = editor.shown();
    assert!(back.points_per_second < fine.points_per_second && back.points_per_second > TimeView::MAX_ZOOM);
}

#[trial]
fn a_modified_wheel_scrolls_time_or_zooms_and_the_wheel_option_swaps_plain_and_cmd() {
    const ROW: usize = 2;
    const DOWN: f32 = -12.0;
    for option in [WheelScroll::Tracks, WheelScroll::Time] {
        let mut rig = rig(Setup { wheel: option, pane: true, room: vec2(600.0, 300.0), ..Setup::new(600.0, 40.0) });
        let area = rig.area();
        // Over the pane, and over the time area below it, above the bar.
        let over_pane = pos2(area.center().x, area.top() + area.height() / 4.0);
        let over_area = pos2(area.center().x, area.top() + area.height() * 0.7);
        /// One turn down at `at`: whether time moved and whether the pane moved.
        fn step(rig: &mut Rig, at: Pos2, modifiers: Modifiers) -> (bool, bool) {
            let (start, row) = (rig.shown().start, rig.row_top(ROW));
            rig.turn(at, DOWN, modifiers);
            (rig.shown().start != start, rig.row_top(ROW) != row)
        }
        let (plain, swapped) = match option {
            WheelScroll::Tracks => (step(&mut rig, over_pane, Modifiers::NONE), step(&mut rig, over_area, Modifiers::CTRL)),
            _ => (step(&mut rig, over_pane, Modifiers::NONE), step(&mut rig, over_pane, Modifiers::CTRL)),
        };
        match option {
            WheelScroll::Tracks => {
                assert_eq!(plain, (false, true), "Tracks: the plain wheel scrolls the pane, not time");
                assert!(swapped.0, "Tracks: Ctrl+wheel scrolls time");
                let shift = step(&mut rig, over_pane, Modifiers::SHIFT);
                assert!(shift.0, "Tracks: Shift+wheel over the pane scrolls time");
            }
            _ => {
                assert_eq!(plain, (true, false), "Time: the plain wheel over the pane scrolls time, not the pane");
                assert_eq!(swapped, (false, true), "Time: Ctrl+wheel over the pane scrolls the pane, not time");
            }
        }
        let before = rig.shown().points_per_second;
        rig.turn(over_area, DOWN, Modifiers::ALT);
        assert!(rig.shown().points_per_second < before, "{option:?}: Alt+wheel zooms");
        let (before, row) = (rig.shown().points_per_second, rig.row_top(ROW));
        rig.turn(over_pane, -DOWN, Modifiers::ALT);
        assert!(rig.shown().points_per_second > before, "{option:?}: Alt+wheel zooms over the pane too");
        assert_eq!(rig.row_top(ROW), row, "{option:?}: Alt+wheel scrolls no pane");
    }
}

#[trial]
fn with_modifier_zooms_a_ctrl_wheel_zooms_unless_alt_belongs_to_the_pane() {
    const ROW: usize = 2;
    const DOWN: f32 = -12.0;
    for option in [WheelScroll::Tracks, WheelScroll::Time] {
        for alt_wheel in [AltWheel::Zoom, AltWheel::Pane] {
            let setup = Setup { wheel: option, modifier_zooms: true, alt_wheel, pane: true, room: vec2(600.0, 300.0), ..Setup::new(600.0, 40.0) };
            let mut rig = rig(setup);
            let area = rig.area();
            // A pane that scrolls lies under this point, at its top: room for a turn down, none for a turn up.
            let at = pos2(area.center().x, area.top() + area.height() / 4.0);
            for turn in [-DOWN, DOWN] {
                let (before, row) = (rig.shown().points_per_second, rig.row_top(ROW));
                rig.turn(at, turn, Modifiers::CTRL);
                let after = rig.shown().points_per_second;
                assert!(if turn == DOWN { after < before } else { after > before }, "{option:?} {alt_wheel:?} {turn}: Ctrl+wheel zooms");
                assert_eq!(rig.row_top(ROW), row, "{option:?} {alt_wheel:?} {turn}: Ctrl+wheel scrolls no pane");
            }
            let before = rig.shown().points_per_second;
            rig.turn(at, DOWN, Modifiers { alt: true, ..Modifiers::CTRL });
            let zoomed = rig.shown().points_per_second < before;
            assert_eq!(zoomed, alt_wheel == AltWheel::Zoom, "{option:?} {alt_wheel:?}: Ctrl+Alt+wheel");
        }
    }
}

/// Whether `icon` is a sideways resize cursor.
fn resizes(icon: CursorIcon) -> bool {
    matches!(icon, CursorIcon::ResizeHorizontal | CursorIcon::ResizeColumn | CursorIcon::ResizeEast | CursorIcon::ResizeWest)
}

/// The first and the last x along the bar where the pointer shows a resize cursor: the thumb's two ends.
fn grips(rig: &mut Rig) -> (f32, f32) {
    let bar = rig.bar();
    let y = bar.center().y;
    let mut hits = Vec::new();
    let mut x = bar.left() + 0.5;
    #[expect(clippy::while_float, reason = "one turn for each point of the bar's width")]
    while x < bar.right() {
        rig.fixture.frame(vec![pointer::moved(pos2(x, y))]);
        if resizes(rig.fixture.cursor_icon()) {
            hits.push(x);
        }
        x += 1.0;
    }
    rig.fixture.frame(vec![pointer::moved(rig.area().center())]);
    let first = *hits.first().expect("the thumb's start end shows the resize cursor");
    let last = *hits.last().expect("the thumb's end end shows the resize cursor");
    (first, last)
}

/// A view over 60 s whose thumb covers a third of the bar.
fn thumb_rig() -> Rig {
    let setup = Setup::new(60.0, 1.0);
    let mut rig = rig(setup);
    let width = f64::from(rig.area().width());
    let content = (setup.end + craft_timeline::time::VIEW_EXTENT_PAST_END).seconds();
    *rig.view.borrow_mut() = TimeView::new(Tick::ZERO, width / (content / 3.0));
    rig.fixture.settle();
    rig
}

#[trial]
fn a_thumb_end_drag_zooms_about_the_other_end_and_escape_restores() {
    let mut rig = thumb_rig();
    let (width, end) = (rig.area().width(), Tick::from_seconds_f64(60.0));
    let y = rig.bar().center().y;

    // An end under the pointer lights the bar.
    let (_, last) = grips(&mut rig);
    rig.fixture.frame(vec![pointer::moved(rig.area().center())]).idle(30);
    let away = rig.fixture.frame_shapes();
    rig.fixture.frame(vec![pointer::moved(pos2(last, y))]).idle(30);
    let on_end = rig.fixture.frame_shapes();
    assert_ne!(away, on_end, "an end under the pointer lights the bar");

    // The end end zooms in about the start.
    let before = rig.shown();
    rig.fixture.drag_at(pos2(last, y), vec2(-width / 8.0, 0.0));
    let narrowed = rig.shown();
    assert!(narrowed.points_per_second > before.points_per_second, "dragging the end in zooms in: {before:?} to {narrowed:?}");
    assert_eq!(narrowed.start, before.start, "the start end stays");

    // The start end zooms in about the end.
    let (first, _) = grips(&mut rig);
    let shown_end = rig.seconds_shown().end;
    rig.fixture.drag_at(pos2(first, y), vec2(width / 16.0, 0.0));
    let after = rig.shown();
    assert!(after.points_per_second > narrowed.points_per_second, "dragging the start in zooms in");
    assert!((rig.seconds_shown().end - shown_end).abs() < shown_end * 0.02, "the end end stays: {shown_end} s, then {:?}", rig.seconds_shown());

    // Outward, the end stops at the floor where the whole span shows.
    let (_, last) = grips(&mut rig);
    rig.fixture.drag_at(pos2(last, y), vec2(width, 0.0));
    let widened = rig.shown().points_per_second;
    assert!(widened < after.points_per_second, "dragging the end out zooms out");
    assert!(widened >= TimeView::least_zoom(end, width) * (1.0 - 1e-9), "never below the floor: {widened}");

    // Escape mid-drag gives back the view held at the press.
    let (_, last) = grips(&mut rig);
    let held = rig.shown();
    rig.fixture.drag_hold_at(pos2(last, y), vec2(-width / 6.0, 0.0));
    assert_ne!(rig.shown(), held, "the drag zooms while it runs");
    rig.fixture.key(Key::Escape, Modifiers::NONE);
    rig.fixture.release_at(pos2(last - width / 6.0, y));
    let restored = rig.shown();
    assert!(same_zoom(restored.points_per_second, held.points_per_second) && restored.start == held.start, "Escape restores {held:?}: {restored:?}");
}

/// Moves the held pointer along the bar from `from` to `to` at `y` in four passes, the last exactly at `to`, then a
/// pass with the pointer still.
fn walk(rig: &mut Rig, from: f32, to: f32, y: f32) {
    for step in 1..=3 {
        rig.fixture.frame(vec![pointer::moved(pos2(from + (to - from) * step as f32 / 4.0, y))]);
    }
    rig.fixture.frame(vec![pointer::moved(pos2(to, y))]);
    rig.fixture.frame(Vec::new());
}

#[trial]
fn a_thumb_drag_past_either_end_and_back_shows_the_same_start_at_the_same_x() {
    let mut rig = thumb_rig();
    let (bar, before) = (rig.bar(), rig.shown());
    let y = bar.center().y;
    let (first, last) = grips(&mut rig);
    let grab = (first + last) / 2.0;
    let x = grab + bar.width() / 6.0;
    rig.fixture.frame(vec![pointer::moved(pos2(grab, y))]);
    rig.fixture.frame(vec![pointer::press(pos2(grab, y))]);
    walk(&mut rig, grab, x, y);
    let at_x = rig.shown();
    assert!(at_x.start > before.start, "the thumb drag scrolls: {before:?} to {at_x:?}");

    // Past the end the view stops at the end; back at the same x it shows what it showed there.
    let past_end = bar.right() + bar.width() / 4.0;
    walk(&mut rig, x, past_end, y);
    let at_end = rig.shown();
    assert!(at_end.start > at_x.start, "past the end the view shows the end: {at_end:?}");
    walk(&mut rig, past_end, x, y);
    assert_eq!(rig.shown().start, at_x.start, "back from past the end, the thumb is where it was at the same x");

    // The same past the start.
    let past_start = bar.left() - bar.width() / 4.0;
    walk(&mut rig, x, past_start, y);
    assert_eq!(rig.shown().start, Tick::ZERO, "past the start the view shows the start");
    walk(&mut rig, past_start, x, y);
    assert_eq!(rig.shown().start, at_x.start, "back from past the start, the thumb is where it was at the same x");
    rig.fixture.release_at(pos2(x, y));
}

#[trial]
fn a_thumb_end_drag_past_its_limit_and_back_shows_the_same_zoom_at_the_same_x() {
    for start_end in [false, true] {
        let mut rig = thumb_rig();
        let (bar, width) = (rig.bar(), rig.area().width());
        let y = bar.center().y;
        // The thumb starts mid-way, so that either end has room to move out.
        rig.view.borrow_mut().start = Tick::from_seconds_f64(rig.seconds_shown().end);
        rig.fixture.settle();
        let (first, last) = grips(&mut rig);
        let (grab, inward, outward) = if start_end { (first, width / 8.0, -width) } else { (last, -width / 8.0, width) };
        let x = grab + inward;
        rig.fixture.frame(vec![pointer::moved(pos2(grab, y))]);
        rig.fixture.frame(vec![pointer::press(pos2(grab, y))]);
        walk(&mut rig, grab, x, y);
        let (at_x, seen) = (rig.shown(), rig.seconds_shown());

        // Far out the end stops; back at the same x the view is what it was there.
        let far = if start_end { bar.left() } else { bar.right() } + outward;
        walk(&mut rig, x, far, y);
        assert!(rig.shown().points_per_second < at_x.points_per_second, "dragging the end out zooms out from {at_x:?}");
        walk(&mut rig, far, x, y);
        let back = rig.shown();
        assert!(same_zoom(back.points_per_second, at_x.points_per_second), "back at the same x the zoom is {at_x:?}: {back:?}");
        let now = rig.seconds_shown();
        assert!((now.start - seen.start).abs() < 0.01 && (now.end - seen.end).abs() < 0.01, "back at the same x: {seen:?}, {now:?}");
        rig.fixture.release_at(pos2(x, y));
    }
}

#[trial]
fn a_view_the_app_moves_during_a_thumb_drag_stays_and_the_drag_goes_on_from_it() {
    let mut rig = thumb_rig();
    let bar = rig.bar();
    let y = bar.center().y;
    let (first, last) = grips(&mut rig);
    let grab = (first + last) / 2.0;
    rig.fixture.frame(vec![pointer::moved(pos2(grab, y))]);
    rig.fixture.frame(vec![pointer::press(pos2(grab, y))]);
    // Once with the pointer within the bar's reach and once past the end of it.
    for x in [grab + bar.width() / 4.0, bar.right() + bar.width() / 4.0] {
        walk(&mut rig, grab, x, y);
        let dragged = rig.shown().start;
        let elsewhere = Tick::from_seconds_f64(dragged.seconds() / 2.0);
        rig.view.borrow_mut().start = elsewhere;
        rig.fixture.frame(Vec::new()).frame(Vec::new());
        assert_eq!(rig.shown().start, elsewhere, "at {x}: a still pointer leaves the app's view");
        let back = x - 8.0;
        walk(&mut rig, x, back, y);
        let moved = rig.shown().start;
        assert!(moved < elsewhere, "at {x}: the thumb goes on from where the app left it: {elsewhere:?} to {moved:?}");
        walk(&mut rig, back, grab, y);
    }
    rig.fixture.release_at(pos2(grab, y));
}

/// On long content one point of the track is more seconds than a zoomed-in view shows.
#[trial]
fn a_zoomed_in_view_the_app_moves_stays_while_the_thumb_is_held_past_the_end() {
    let mut rig = rig(Setup::new(3600.0, 60.0));
    rig.view.borrow_mut().start = Tick::from_seconds_f64(1800.0);
    rig.fixture.settle();
    let bar = rig.bar();
    let y = bar.center().y;
    let (first, last) = grips(&mut rig);
    let grab = (first + last) / 2.0;
    let past_end = bar.right() + bar.width() / 4.0;
    rig.fixture.frame(vec![pointer::moved(pos2(grab, y))]);
    rig.fixture.frame(vec![pointer::press(pos2(grab, y))]);
    walk(&mut rig, grab, past_end, y);
    let shown = rig.seconds_shown();
    // Half of what shows, and less than one point of the track.
    let by = (shown.end - shown.start) / 2.0;
    assert!(by < 3600.0 / f64::from(bar.width()), "one track point is more than {by} s");
    let elsewhere = Tick::from_seconds_f64(shown.start - by);
    rig.view.borrow_mut().start = elsewhere;
    rig.fixture.frame(Vec::new()).frame(Vec::new());
    assert_eq!(rig.shown().start, elsewhere, "a still pointer leaves the app's view");
    rig.fixture.release_at(pos2(past_end, y));
}

#[trial]
fn the_zoom_bar_shows_the_resize_cursor_over_its_thumb_ends_and_keeps_it_through_an_end_drag() {
    let mut rig = thumb_rig();
    let y = rig.bar().center().y;
    let (first, last) = grips(&mut rig);
    let middle = (first + last) / 2.0;
    assert!(first < middle && middle < last, "the two ends stand apart: {first} and {last}");
    rig.fixture.frame(vec![pointer::moved(pos2(middle, y))]);
    assert!(!resizes(rig.fixture.cursor_icon()), "the thumb's middle shows no resize cursor");

    // An end drag keeps the cursor with the pointer off the bar.
    let off = vec2(-(last - middle) / 2.0, -rig.bar().height() * 4.0);
    rig.fixture.drag_hold_at(pos2(last, y), off);
    assert!(resizes(rig.fixture.cursor_icon()), "the end drag keeps the resize cursor off the bar: {:?}", rig.fixture.cursor_icon());
    rig.fixture.release_at(pos2(last, y) + off);

    // A middle-button drag over the thumb shows none.
    let at = pos2(middle, y);
    rig.fixture.frame(vec![pointer::moved(at)]);
    rig.fixture.frame(vec![pointer::middle(at, true)]);
    for step in 1..=4 {
        rig.fixture.frame(vec![pointer::moved(at + vec2(step as f32 * 6.0, 0.0))]);
        assert!(!resizes(rig.fixture.cursor_icon()), "a middle drag shows no resize cursor");
    }
    rig.fixture.frame(vec![pointer::middle(at + vec2(24.0, 0.0), false)]);
}

/// The view a fitted strip over a 10 s to 30 s source settles at, and the strip's width; with `origin` the fit starts
/// there.
fn fitted_strip(origin: Option<Tick>) -> (TimeView, f32) {
    let view = Rc::new(RefCell::new(TimeView::new(Tick::ZERO, 100.0)));
    let width = Rc::new(Cell::new(0.0));
    let (kept, seen) = (view.clone(), width.clone());
    let mut fitted = true;
    let mut fixture = Fixture::new(move |ui| {
        let mut view = kept.borrow_mut();
        let strip = TimelineView::new("Time", Bind::bound(&mut *view), TimeFormat::timecode(FrameRate::FPS_30), seconds(30.0))
            .strip()
            .fitted(Bind::bound(&mut fitted));
        let strip = match origin {
            Some(origin) => strip.fit_origin(origin),
            None => strip,
        };
        let out = strip.show(ui, |ui, _| {
            ui.allocate_space(vec2(ui.available_width(), 20.0));
        });
        seen.set(out.output.view.response.rect.width());
    });
    fixture.room(vec2(600.0, 80.0)).settle();
    let settled = *view.borrow();
    (settled, width.get())
}

/// A fitted strip given its source's origin shows its span, the origin to the end, with only a sliver of room (for a
/// head or flag) at each end; without one it shows the whole sequence from zero with room past its end.
#[trial]
fn a_fitted_strip_from_an_origin_shows_its_span_with_a_sliver_at_each_end() {
    let (exact, width) = fitted_strip(Some(seconds(10.0)));
    assert!(exact.start < seconds(10.0), "the fit leaves room before the origin: {:?}", exact.start);
    let before = (seconds(10.0) - exact.start).seconds() * exact.points_per_second;
    let shown = f64::from(width) / exact.points_per_second;
    let after = (shown - 20.0) * exact.points_per_second - before;
    assert!(after > 0.0, "the fit leaves room past the end: {after}");
    assert!((before - after).abs() < 0.5, "the room is the same at both ends: {before} and {after}");
    assert!(before < f64::from(width) / 20.0, "the room is a sliver of the strip, which the span fills: {before} of {width}");
    let (whole, _) = fitted_strip(None);
    assert_eq!(whole.start, Tick::ZERO, "the plain fit starts at zero");
    assert!(whole.points_per_second < exact.points_per_second, "the plain fit shows more time");
}

/// A host's command scoped around the time area, bound to a Cmd arrow the area does not act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "host", scope = "trial.time")]
#[non_exhaustive]
pub enum HostCommand {
    #[command(label = "Nudge Right", default = "Cmd+Right")]
    NudgeRight,
}

/// With the time area focused, Cmd+Right (no move of the area's own) runs the command scoped around it, and a bare
/// Right still steps the playhead and runs no command.
#[trial]
fn a_cmd_arrow_the_time_area_leaves_reaches_a_scoped_command_and_a_bare_arrow_moves_the_playhead() {
    let mut view = TimeView::new(Tick::ZERO, 40.0);
    let runs = Rc::new(Cell::new(0_usize));
    let moved = Rc::new(Cell::new(None::<Tick>));
    let id = Rc::new(Cell::new(None));
    let (counted, seen, area) = (runs.clone(), moved.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.max_rect();
        Stack::new().sizing(Sizing::Fill).command_scope(<HostCommand as CommandSet>::SCOPE).show_at(ui, room, |ui, cx| {
            while cx.take_command::<HostCommand>().is_some() {
                counted.set(counted.get() + 1);
            }
            let format = TimeFormat::timecode(FrameRate::FPS_30);
            let out = TimelineView::new(AREA, Bind::bound(&mut view), format, seconds(60.0)).show(ui, |_, _| {});
            if let Some(to) = out.output.playhead.as_ref().and_then(|edit| edit.value()) {
                seen.set(Some(*to));
            }
            area.set(Some(out.output.view.response.id));
        });
    });
    fixture.room(vec2(600.0, 200.0)).settle();
    request(fixture.ctx(), FocusTarget::Id(id.get().expect("the view ran")));
    fixture.settle();
    fixture.key(Key::ArrowRight, Modifiers::COMMAND).settle();
    assert_eq!(runs.get(), 1, "Cmd+Right ran the scoped command");
    assert_eq!(moved.get(), None, "and moved no playhead");
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert!(moved.get().is_some_and(|to| to > Tick::ZERO), "a bare Right stepped the playhead forward");
    assert_eq!(runs.get(), 1, "and ran no command");
}

/// The room past the end the plain fit of a strip over 30 s leaves under `look`, in points.
fn fit_room(look: TimelineLook) -> f64 {
    let view = Rc::new(RefCell::new(TimeView::new(Tick::ZERO, 100.0)));
    let width = Rc::new(Cell::new(0.0));
    let (kept, seen) = (view.clone(), width.clone());
    let mut fitted = true;
    let mut fixture = Fixture::new(move |ui| {
        let mut view = kept.borrow_mut();
        let out = TimelineView::new("Time", Bind::bound(&mut *view), TimeFormat::timecode(FrameRate::FPS_30), seconds(30.0))
            .strip()
            .fitted(Bind::bound(&mut fitted))
            .show(ui, |ui, _| {
                ui.allocate_space(vec2(ui.available_width(), 20.0));
            });
        seen.set(out.output.view.response.rect.width());
    });
    fixture.root_value(look).room(vec2(600.0, 80.0)).settle();
    let settled = *view.borrow();
    f64::from(width.get()) - 30.0 * settled.points_per_second
}

/// The plain fit leaves a sliver of room past the sequence's end; a video editor's (`TimelineLook::Video`) leaves
/// more, so empty time shows past the last clip.
#[trial]
fn the_video_look_fits_the_sequence_with_more_room_past_its_end() {
    let (standard, video) = (fit_room(TimelineLook::Standard), fit_room(TimelineLook::Video));
    assert!(standard > 0.0, "the standard fit leaves room past the end: {standard}");
    assert!(video > 2.0 * standard, "the video fit leaves more room past the end: {video} against {standard}");
}

/// The body's room and the view's rect of a full view under `look`.
fn body_and_view(look: TimelineLook) -> (Rect, Rect) {
    let body = Rc::new(Cell::new(Rect::NOTHING));
    let seen = body.clone();
    let shown = Rc::new(Cell::new(Rect::NOTHING));
    let view_rect = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut view = TimeView::new(Tick::ZERO, 40.0);
        let out = TimelineView::new(AREA, Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_30), seconds(60.0)).show(ui, |ui, _| {
            seen.set(ui.max_rect());
        });
        view_rect.set(out.output.view.response.rect);
    });
    fixture.root_value(look).room(vec2(600.0, 200.0)).settle();
    (body.get(), shown.get())
}

/// The zoom bar floats over the time area's bottom edge, so the body has the view's whole height; under
/// `TimelineLook::Video` it takes its own row under the panes, and the body ends above it.
#[trial]
fn the_zoom_bar_floats_over_the_time_area_unless_the_video_look_gives_it_a_row() {
    let (body, view) = body_and_view(TimelineLook::Standard);
    assert!((body.bottom() - view.bottom()).abs() < 0.5, "the standard body reaches the view's bottom: {body:?} in {view:?}");
    let (body, view) = body_and_view(TimelineLook::Video);
    assert!(body.bottom() < view.bottom() - 2.0, "the video body ends above the bar's row: {body:?} in {view:?}");
}
