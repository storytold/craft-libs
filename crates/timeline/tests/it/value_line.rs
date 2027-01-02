//! The value line a clip lane hosts: level drags, keys, and how its presses rank against the clip under it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::{CancelReason, EditEvent, Mixed, SelectionChange};
use craft_timeline::ui::{ClipLane, ContextTarget, LineOwner, Timeline, TimelineEdit, TimelineTool, TimelineView, ValueLineEdit, ValueTool};
use craft_timeline::{
    ClipId, ClipInfo, FrameRate, Tick, TimeFormat, TimeRange, TimeView, TimelineModel, TrackId, TrackInfo, TrackKind, ValueBend, ValueKey,
    ValueLineInfo,
};
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::testing::access::Declared;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Color32, Key, Modifiers, Pos2, Rect, Shape, pos2, vec2};

const POINTS_PER_SECOND: f64 = 40.0;
const A1: TrackId = TrackId(1);
const ALPHA: ClipId = ClipId(1);
/// The clip runs from 2 s to 6 s; its line sits at half height, with keys at 3 s and 5 s.
const CLIP_START: f64 = 2.0;
const CLIP_END: f64 = 6.0;
const LEVEL: f32 = 0.5;

fn seconds(at: f64) -> Tick {
    Tick::from_seconds_f64(at)
}

struct Model {
    view: TimeView,
    selection: Vec<ClipId>,
    enabled: bool,
    keys: Vec<ValueKey>,
    points: Vec<(Tick, f32)>,
    /// The line is A1's track line instead of the clip's.
    on_track: bool,
    /// A1's height, when not the default.
    height: Option<f32>,
    /// The bends of the line's segments.
    bends: Vec<ValueBend>,
    /// A second clip, without a line, lies on the first over this time: a drag's preview carried it there.
    over: Option<(f64, f64)>,
    /// A third clip, without a line, listed after the second, over this time.
    next: Option<(f64, f64)>,
}

impl Model {
    /// The line through the clip's ends and its keys, flat at the level.
    fn redraw(&mut self) {
        self.keys.sort_by_key(|key| key.at);
        self.points = std::iter::once((seconds(CLIP_START), LEVEL))
            .chain(self.keys.iter().map(|key| (key.at, key.position)))
            .chain(std::iter::once((seconds(CLIP_END), LEVEL)))
            .collect();
    }
}

impl TimelineModel for Model {
    fn duration(&self) -> Tick {
        seconds(60.0)
    }

    fn format(&self) -> TimeFormat {
        TimeFormat::timecode(FrameRate::FPS_24)
    }

    fn playhead(&self) -> Tick {
        Tick::ZERO
    }

    fn view(&mut self) -> &mut TimeView {
        &mut self.view
    }

    fn tracks(&self) -> Vec<TrackInfo<'_>> {
        vec![TrackInfo {
            id: A1,
            kind: TrackKind::Audio,
            name: "A1",
            height: self.height,
            depth: 0,
            label: None,
            locked: Some(false),
            targeted: None,
            sync_lock: None,
            enabled: None,
            muted: None,
            solo: None,
            source_patch: None,
            actions: &[],
            detail: None,
            custom: None,
        }]
    }

    fn clips(&self, track: TrackId, visible: TimeRange) -> Vec<ClipInfo<'_>> {
        let range = TimeRange::from_bounds(seconds(CLIP_START), seconds(CLIP_END));
        if track != A1 || !range.overlaps(&visible) {
            return Vec::new();
        }
        let clip = |id, name, range| ClipInfo { id, track: A1, range, name, label: None, enabled: self.enabled, source: None, ..Default::default() };
        let over = self.over.map(|(start, end)| clip(ClipId(2), "beta", TimeRange::from_bounds(seconds(start), seconds(end))));
        let next = self.next.map(|(start, end)| clip(ClipId(3), "gamma", TimeRange::from_bounds(seconds(start), seconds(end))));
        std::iter::once(clip(ALPHA, "alpha", range)).chain(over).chain(next).collect()
    }

    fn selection(&self) -> &[ClipId] {
        &self.selection
    }

    fn clip_line(&self, clip: ClipId) -> Option<ValueLineInfo<'_>> {
        (clip == ALPHA && !self.on_track)
            .then(|| ValueLineInfo::new(&self.points, &self.keys, "timeline.clip.1.volume").name("Volume").bends(&self.bends))
    }

    fn track_line(&self, track: TrackId) -> Option<ValueLineInfo<'_>> {
        (track == A1 && self.on_track).then(|| ValueLineInfo::new(&self.points, &self.keys, "timeline.track.1.volume").name("Track volume"))
    }
}

#[derive(Default)]
struct Seen {
    edits: Vec<TimelineEdit>,
    tool: TimelineTool,
    /// Every pass of a frame runs twice: the second pass gets none of the frame's input.
    twice: bool,
}

fn panel() -> (Fixture, Rc<RefCell<Model>>, Rc<RefCell<Seen>>) {
    panel_at(TimeView::new(Tick::ZERO, POINTS_PER_SECOND))
}

fn panel_at(view: TimeView) -> (Fixture, Rc<RefCell<Model>>, Rc<RefCell<Seen>>) {
    let mut model = Model {
        view,
        selection: Vec::new(),
        enabled: true,
        keys: vec![ValueKey::new(seconds(3.0), LEVEL), ValueKey::new(seconds(5.0), LEVEL)],
        points: Vec::new(),
        on_track: false,
        height: None,
        bends: Vec::new(),
        over: None,
        next: None,
    };
    model.redraw();
    let model = Rc::new(RefCell::new(model));
    let seen = Rc::new(RefCell::new(Seen::default()));
    let (shown_model, shown_seen) = (model.clone(), seen.clone());
    let mut fixture = Fixture::new(move |ui| {
        let (mut model, mut seen) = (shown_model.borrow_mut(), shown_seen.borrow_mut());
        if seen.twice && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the frame runs twice");
        }
        let out = Timeline::new("Timeline", &mut *model).tool(seen.tool).show(ui);
        for edit in &out.edits {
            match edit {
                TimelineEdit::Select { change: SelectionChange::Set(clips), .. } => model.selection = clips.clone(),
                TimelineEdit::Line { edit: EditEvent::Set { after, .. }, .. } => {
                    match after {
                        ValueLineEdit::AddKey { at, position, .. } => model.keys.push(ValueKey::new(*at, *position)),
                        ValueLineEdit::DeleteKey { at, .. } => model.keys.retain(|key| key.at != *at),
                        _ => {}
                    }
                    model.redraw();
                }
                _ => {}
            }
        }
        seen.edits.extend(out.edits);
    });
    fixture.room(vec2(900.0, 400.0));
    fixture.settle();
    (fixture, model, seen)
}

/// The line's edits since the last clear, each with its owner.
fn line_events(seen: &Seen) -> Vec<(LineOwner, EditEvent<ValueLineEdit>)> {
    seen.edits
        .iter()
        .filter_map(|edit| match edit {
            TimelineEdit::Line { owner, edit, .. } => Some((*owner, edit.clone())),
            _ => None,
        })
        .collect()
}

fn committed(seen: &Seen) -> Option<ValueLineEdit> {
    line_events(seen).into_iter().rev().find_map(|(_, event)| match event {
        EditEvent::Commit { after, .. } => Some(after),
        _ => None,
    })
}

fn sets(seen: &Seen) -> Vec<ValueLineEdit> {
    line_events(seen)
        .into_iter()
        .filter_map(|(_, event)| match event {
            EditEvent::Set { after, .. } => Some(after),
            _ => None,
        })
        .collect()
}

/// Where the clip and its line are: the clip's body and the line's height.
struct Place {
    clip: Rect,
    line_y: f32,
}

impl Place {
    fn of(fixture: &Fixture) -> Place {
        let clip = fixture.by_label("alpha").expect("the clip is in view").rect;
        let line = fixture.by_label("Volume").expect("the clip's line is shown").rect;
        assert!(clip.contains(line.center()), "the line lies on its clip: {line:?} in {clip:?}");
        Place { clip, line_y: line.center().y }
    }

    /// The point on the line at `at` seconds.
    fn at(&self, at: f64) -> Pos2 {
        let share = ((at - CLIP_START) / (CLIP_END - CLIP_START)) as f32;
        pos2(self.clip.left() + share * self.clip.width(), self.line_y)
    }
}

fn secondary_click(fixture: &mut Fixture, at: Pos2) {
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.frame(Vec::new());
}

/// The line's updates since the last clear.
fn updates(seen: &Seen) -> usize {
    line_events(seen).iter().filter(|(_, event)| matches!(event, EditEvent::Update { .. })).count()
}

/// Assistive technology sets the level of a flat line and the height of a bend, each as one `Set`. A line at several
/// levels has no one value to set.
#[trial]
fn a_set_value_request_sets_a_flat_lines_level_and_a_bends_height() {
    let (mut fixture, model, seen) = panel();
    seen.borrow_mut().twice = true;
    model.borrow_mut().bends = vec![ValueBend::new(1, seconds(4.0), LEVEL)];
    fixture.settle();
    let mut ask = |name: &str, value: f64| {
        seen.borrow_mut().edits.clear();
        let target = fixture.by_label(name).expect("the line's part is shown");
        fixture.access(AccessActionKind::SetValue(value), &target).settle();
        assert_eq!(line_events(&seen.borrow()).len(), sets(&seen.borrow()).len(), "{name} {value}: a request is one Set");
        sets(&seen.borrow())
    };
    assert!(matches!(ask("Volume", 0.75)[..], [ValueLineEdit::Level { between: None, position: 0.75, .. }]));
    assert!(ask("Volume", f64::from(LEVEL)).is_empty(), "the level it has is no edit");
    let raised = ask("Volume bend 2", 0.75);
    assert!(matches!(raised[..], [ValueLineEdit::Bend { segment: 1, position: 0.75, travel, .. }] if travel < 0.0), "{raised:?}");

    model.borrow_mut().keys[0].position = 0.25;
    model.borrow_mut().bends[0].position = 1.1;
    model.borrow_mut().redraw();
    fixture.settle();
    let bend = fixture.by_label("Volume bend 2").expect("the bend is shown");
    let shown = fixture.tree().numeric_of(bend.node).and_then(|number| number.value).expect("the bend has a position");
    seen.borrow_mut().edits.clear();
    fixture.access(AccessActionKind::SetValue(shown), &bend).settle();
    assert!(line_events(&seen.borrow()).is_empty());

    let line = fixture.by_label("Volume").expect("the line is shown");
    assert!(!fixture.tree().declares_key(line.node, Declared::SetValue), "a line at two levels offers no value to set");
}

#[trial]
fn a_lane_without_an_editing_tool_offers_no_value_to_set() {
    let tool = Rc::new(Cell::new(Some(TimelineTool::Selection)));
    let shown = tool.clone();
    let mut fixture = Fixture::new(move |ui| {
        let points = [(seconds(2.0), LEVEL), (seconds(6.0), LEVEL)];
        let keys = points.map(|(at, position)| ValueKey::new(at, position));
        let bends = [ValueBend::new(0, seconds(4.0), LEVEL)];
        let line = ValueLineInfo::new(&points, &keys, "curve").name("Curve").bends(&bends);
        let view = Bind::given(TimeView::new(Tick::ZERO, POINTS_PER_SECOND));
        TimelineView::new("Time", view, TimeFormat::timecode(FrameRate::FPS_30), seconds(10.0)).plain().show(ui, |ui, _| {
            ClipLane::new(&[]).track(A1).tool(shown.get()).lines(&|_| None, Some(line.clone())).sizing(Sizing::Fill).show(ui);
        });
    });
    fixture.room(vec2(600.0, 180.0)).settle();
    let parts = ["Curve", "Curve bend 1"].map(|name| fixture.by_label(name).expect("the line's part"));
    for part in &parts {
        assert!(fixture.tree().declares_key(part.node, Declared::SetValue));
    }
    tool.set(None);
    fixture.settle();
    for part in &parts {
        assert!(fixture.tree().numeric_of(part.node).is_some(), "the lane still shows the line");
        assert!(!fixture.tree().declares_key(part.node, Declared::SetValue));
    }
}

#[trial]
fn a_read_only_line_drops_set_value_in_an_editable_host() {
    use craft_behavior::Metrics;
    use craft_timeline::ui::{ValueLine, ValueLineLook, time_axis};
    use craft_ui::contract::{Access, Common, Component, Cx, PartsCx, Role};
    use craft_ui::style::{ComponentStyle, StyleCx};

    #[derive(Clone, Debug, PartialEq, ComponentStyle)]
    struct LineHostStyle {
        #[style(metrics)]
        metrics: Metrics,
        line: ValueLineLook,
    }

    #[derive(Component)]
    #[component(unregistered)]
    struct LineHost<'a> {
        #[common]
        common: Common,
        line: ValueLine<'a>,
        edits: &'a Cell<usize>,
    }

    impl Component for LineHost<'_> {
        const ROLE: Role = Role::GROUP;
        type Style = LineHostStyle;
        type Output = egui::Response;

        fn style(cx: &StyleCx<'_>, _: LineHostStyleKey) -> LineHostStyle {
            LineHostStyle { metrics: Metrics::new(), line: ValueLineLook::of(cx) }
        }

        fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
            let axis = time_axis(&cx.env).expect("the view's time axis");
            let look = cx.style.line.clone();
            self.line.parts(&axis, &look, false, cx);
        }

        fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
            let axis = time_axis(&cx.env).expect("the view's time axis");
            self.line.access(access, &axis, &cx.style.line);
        }

        fn update(&mut self, cx: &mut Cx<'_, Self>) {
            let axis = time_axis(&cx.env).expect("the view's time axis");
            let look = cx.style.line.clone();
            if self.line.update(&axis, &look, false, cx).edit.is_some() {
                self.edits.set(self.edits.get() + 1);
            }
        }

        fn finish(self, cx: Cx<'_, Self>) -> Self::Output {
            cx.response.clone()
        }
    }

    let frozen = Rc::new(Cell::new(false));
    let edits = Rc::new(Cell::new(0));
    let (read_only, seen) = (frozen.clone(), edits.clone());
    let mut fixture = Fixture::new(move |ui| {
        let points = [(seconds(2.0), LEVEL), (seconds(6.0), LEVEL)];
        let info = ValueLineInfo::new(&points, &[], "curve").name("Curve");
        let view = Bind::given(TimeView::new(Tick::ZERO, POINTS_PER_SECOND));
        TimelineView::new("Time", view, TimeFormat::timecode(FrameRate::FPS_30), seconds(10.0)).plain().show(ui, |ui, _| {
            let rect = ui.available_rect_before_wrap();
            let line = ValueLine::new(LineOwner::Strip, info.clone(), rect).read_only(read_only.get());
            LineHost { common: Common::new(), line, edits: &seen }.show_at(ui, rect);
        });
    });
    fixture.room(vec2(600.0, 180.0)).settle();
    let line = fixture.by_label("Curve").expect("the line");
    fixture.access(AccessActionKind::SetValue(0.75), &line).settle();
    assert_eq!(edits.get(), 1);

    frozen.set(true);
    fixture.access(AccessActionKind::SetValue(0.75), &line).settle();
    assert_eq!(edits.get(), 1);
    assert!(!fixture.tree().declares_key(line.node, Declared::SetValue));
}

#[trial]
fn a_set_value_request_during_a_level_drag_is_dropped() {
    let (mut fixture, _, seen) = panel();
    let line = fixture.by_label("Volume").expect("the line is shown");
    let from = Place::of(&fixture).at(4.0);
    fixture.drag_hold_at(from, vec2(12.0, -2.0));
    fixture.access(AccessActionKind::SetValue(1.0), &line).settle();
    assert!(sets(&seen.borrow()).is_empty(), "{:?}", line_events(&seen.borrow()));
}

/// Regression: a held level or key drag reported an update in every frame it rested, so a host that redraws on each
/// update ran every frame of a still drag twice. It reports an update when it changes, and again once the pointer moves
/// on; the release commits it.
#[trial]
fn a_resting_line_or_key_drag_reports_no_new_update_until_it_moves() {
    let (mut fixture, _, seen) = panel();
    let place = Place::of(&fixture);
    // Across, so the key moves in time, and a little up, so the level moves without reaching the band's top.
    let by = vec2(12.0, -2.0);
    // The level between the keys, then the key at 3 s.
    for from in [place.at(4.0), place.at(3.0)] {
        seen.borrow_mut().edits.clear();
        fixture.drag_hold_at(from, by);
        fixture.frame(vec![pointer::moved(from + by * 1.5)]);
        assert!(updates(&seen.borrow()) > 0, "premise: the drag runs");
        seen.borrow_mut().edits.clear();
        for _ in 0..4 {
            fixture.frame(vec![pointer::moved(from + by * 1.5)]);
        }
        assert_eq!(updates(&seen.borrow()), 0, "a resting drag reports no update");
        fixture.frame(vec![pointer::moved(from + by * 2.0)]);
        assert!(updates(&seen.borrow()) > 0, "the drag reports again once the pointer moves on");
        fixture.release_at(from + by * 2.0);
        assert!(committed(&seen.borrow()).is_some(), "the release commits the drag");
    }
}

/// A key drag whose key scrolls out of the line's band mid-drag still ends: the line hears the release though the
/// key is no longer declared, so the host's gesture closes.
#[trial]
fn a_key_drag_scrolled_out_of_view_still_ends() {
    let (mut fixture, model, seen) = panel();
    let place = Place::of(&fixture);
    let from = place.at(3.0);
    fixture.drag_hold_at(from, vec2(12.0, 0.0));
    assert!(line_events(&seen.borrow()).iter().any(|(_, event)| matches!(event, EditEvent::Begin { .. })), "premise: the key drag began");
    // The view moves on past the key: the key's glyph leaves the band, the clip and its line stay in view.
    model.borrow_mut().view = TimeView::new(seconds(4.0), POINTS_PER_SECOND);
    fixture.frame(vec![pointer::moved(from + vec2(16.0, 0.0))]);
    fixture.release_at(from + vec2(16.0, 0.0));
    fixture.settle();
    let events = line_events(&seen.borrow());
    let begun = events.iter().filter(|(_, event)| matches!(event, EditEvent::Begin { .. })).count();
    let closed = events.iter().filter(|(_, event)| matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. })).count();
    assert_eq!(closed, begun, "every begun drag closes: {events:?}");
}

/// Regression: a track's line spanned its whole lane, name band too, so the level a clip's line drew under the clip's
/// name stood higher on the track's line (production drew both under the name). The same level stands at one height.
#[trial]
fn a_level_stands_at_one_height_on_a_tracks_line_and_a_clips() {
    let (mut fixture, model, _) = panel();
    // Tall enough for a name band over the line, as an audio track production shows its lines on.
    model.borrow_mut().height = Some(64.0);
    fixture.settle();
    let clip = fixture.by_label("Volume").expect("the clip's line is shown").rect.center().y;
    model.borrow_mut().on_track = true;
    fixture.settle();
    let track = fixture.by_label("Track volume").expect("the track's line is shown").rect.center().y;
    assert!((track - clip).abs() <= 0.5, "the level stands at one height: track {track}, clip {clip}");
}

/// A track's line takes a click anywhere in its band while keys are being added (the lane under the clips' name band,
/// as a clip's line): the click adds one key at its own time and height, off the line and past the clip. While not
/// adding, that click adds nothing.
#[trial]
fn adding_keys_a_click_anywhere_in_a_tracks_lane_adds_a_key_there() {
    let (mut fixture, model, seen) = panel();
    model.borrow_mut().on_track = true;
    fixture.settle();
    let clip = fixture.by_label("alpha").expect("the clip is in view").rect;
    let line = fixture.by_label("Track volume").expect("the track's line is shown").rect.center().y;
    // Past the clip's end, halfway between the lane's top and the line at half height: far from the line.
    let off_line = pos2(clip.right() + 2.0 * POINTS_PER_SECOND as f32, (clip.top() + line) / 2.0);

    fixture.click_at(off_line);
    assert!(sets(&seen.borrow()).is_empty(), "while not adding, a click off the line adds no key");

    seen.borrow_mut().edits.clear();
    seen.borrow_mut().tool = TimelineTool::Pen;
    fixture.settle();
    // Apart from the click before, so the two are no double click.
    fixture.advance(1.0);
    fixture.click_at(off_line);
    let events = line_events(&seen.borrow());
    assert!(events.iter().all(|(owner, _)| *owner == LineOwner::Track(A1)), "the track's line reports: {events:?}");
    match sets(&seen.borrow()).as_slice() {
        [ValueLineEdit::AddKey { at, position, .. }] => {
            assert!(*at > seconds(CLIP_END), "the key is at the click's time, past the clip: {at:?}");
            assert!(*position > LEVEL, "the key is at the click's height, above the line: {position}");
        }
        other => panic!("one click in the lane adds one key: {other:?}"),
    }
}

/// Draw is a pencil on a clip's line too: a click on the line adds one key where it clicked, as the Pen's does
/// (LoopCraft's pencil, "click to add a point").
#[trial]
fn the_draw_tool_adds_a_key_where_it_clicks_on_a_clips_line() {
    let (mut fixture, _, seen) = panel();
    let place = Place::of(&fixture);
    seen.borrow_mut().tool = TimelineTool::Draw;
    fixture.settle();
    fixture.click_at(place.at(4.0) + vec2(3.0, 0.0));
    match sets(&seen.borrow()).as_slice() {
        [ValueLineEdit::AddKey { at, .. }] => assert!(*at > seconds(3.0) && *at < seconds(5.0), "the key is where the click was: {at:?}"),
        other => panic!("a Draw click on the line adds one key: {other:?}"),
    }
}

/// The pencil's click anywhere on a clip's body, off its line, adds a key at the click's time and height (LoopCraft's
/// click anywhere on an automation clip adds a point there; above the line's band, at the top).
#[trial]
fn the_draw_tools_click_off_a_clips_line_adds_a_key_where_it_clicks() {
    let (mut fixture, _, seen) = panel();
    let place = Place::of(&fixture);
    seen.borrow_mut().tool = TimelineTool::Draw;
    fixture.settle();
    fixture.click_at(pos2(place.at(4.0).x + 3.0, place.clip.top() + 2.0));
    match sets(&seen.borrow()).as_slice() {
        [ValueLineEdit::AddKey { at, position }] => {
            assert!(*at > seconds(3.0) && *at < seconds(5.0), "the key is at the click's time: {at:?}");
            assert!(*position > LEVEL, "the key is at the click's height, above the line: {position}");
        }
        other => panic!("a Draw click off the line adds one key: {other:?}"),
    }
}

/// The pencil's click on a clip's body adds its key also right after a click just above the clip: that one is no first
/// click of a double click on the clip.
#[trial]
fn the_draw_tools_click_on_a_clip_right_after_one_above_it_adds_a_key() {
    let (mut fixture, _, seen) = panel();
    let place = Place::of(&fixture);
    seen.borrow_mut().tool = TimelineTool::Draw;
    fixture.settle();
    let (x, top) = (place.at(4.0).x + 3.0, place.clip.top());
    fixture.click_at(pos2(x, top - 1.5)).click_at(pos2(x, top + 1.5));
    let seen = seen.borrow();
    assert!(matches!(sets(&seen).as_slice(), [ValueLineEdit::AddKey { .. }]), "the click on the clip adds one key: {:?}", sets(&seen));
    assert!(!seen.edits.iter().any(|edit| matches!(edit, TimelineEdit::OpenClip(_))), "and opens no clip: {:?}", seen.edits);
}

/// A double click on a clip's line under the pencil opens the clip, as one on its body does (LoopCraft's automation
/// clip opens its editor): the first click adds its key, and the second adds none.
#[trial]
fn a_double_click_on_a_clips_line_opens_the_clip() {
    let (mut fixture, _, seen) = panel();
    let place = Place::of(&fixture);
    seen.borrow_mut().tool = TimelineTool::Draw;
    fixture.settle();
    let at = place.at(4.0) + vec2(3.0, 0.0);
    fixture.click_at(at);
    fixture.click_at(at);
    let seen = seen.borrow();
    assert!(seen.edits.iter().any(|edit| matches!(edit, TimelineEdit::OpenClip(_))), "the double click opens the clip: {:?}", seen.edits);
    assert_eq!(sets(&seen).iter().filter(|set| matches!(set, ValueLineEdit::AddKey { .. })).count(), 1, "only the first click adds a key");
}

/// A drag on the line moves its level between the keys around the press; a key drag moves the key in time and value
/// but stops a frame short of its neighbour; Escape ends a key drag with the edit it began from. A press on a key
/// beats the line, and a press on the clip's edge beats the line at the same point. A primary and a secondary click on
/// the line while not adding reach the clip. With the Pen tool a click on the line adds one frame-snapped key, also when
/// the frame runs a second pass; Delete removes the focused key.
#[trial]
fn value_line_drags_levels_keys_and_ranks_between_body_and_edges() {
    let (mut fixture, model, seen) = panel();
    let place = Place::of(&fixture);
    let frame = FrameRate::FPS_24.tick_of(1);

    // The level between the keys at 3 s and 5 s.
    fixture.drag_at(place.at(4.0), vec2(0.0, -10.0));
    match committed(&seen.borrow()) {
        Some(ValueLineEdit::Level { between, position, .. }) => {
            assert_eq!(between, Some((seconds(3.0), seconds(5.0))), "the level moves between the keys around the press");
            assert!(position > LEVEL, "dragging up raises the level: {position}");
        }
        other => panic!("a drag on the line commits a level: {other:?}"),
    }
    assert!(line_events(&seen.borrow()).iter().all(|(owner, _)| *owner == LineOwner::Clip(ALPHA)), "the clip's line reports");

    // The key at 3 s, pressed where it lies on the line, dragged past its neighbour at 5 s.
    seen.borrow_mut().edits.clear();
    fixture.drag_at(place.at(3.0), place.at(5.5) - place.at(3.0) + vec2(0.0, -10.0));
    match committed(&seen.borrow()) {
        Some(ValueLineEdit::MoveKey { from, to, position, .. }) => {
            assert_eq!(from, seconds(3.0), "the press on the key moved the key, not the line");
            assert!(to > from && to <= seconds(5.0) - frame, "the key stops a frame short of its neighbour: {to:?}");
            assert_eq!(FrameRate::FPS_24.snap_nearest(to), to, "the key lands on a frame");
            assert!(position > LEVEL, "the key moved up too: {position}");
        }
        other => panic!("a drag on a key commits a key move: {other:?}"),
    }

    // Escape during a key drag ends it with the edit it began from.
    seen.borrow_mut().edits.clear();
    fixture.drag_hold_at(place.at(3.0), vec2(20.0, 0.0));
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.release_at(place.at(3.0) + vec2(20.0, 0.0));
    let events = line_events(&seen.borrow());
    let restored = events.iter().find_map(|(_, event)| match event {
        EditEvent::Cancel { reason, before, .. } => Some((*reason, before.clone())),
        _ => None,
    });
    match restored {
        Some((CancelReason::Escape, Some(Mixed::Same(ValueLineEdit::MoveKey { from, to, .. })))) => {
            assert_eq!((from, to), (seconds(3.0), seconds(3.0)), "Escape restores the key where it was");
        }
        other => panic!("Escape cancels the key drag: {other:?}"),
    }
    assert!(committed(&seen.borrow()).is_none(), "the release after Escape commits nothing");

    // The clip's edge at the line's height: the trim wins over the line.
    seen.borrow_mut().edits.clear();
    fixture.drag_at(pos2(place.clip.left() + 1.0, place.line_y), vec2(20.0, 0.0));
    {
        let seen = seen.borrow();
        assert!(seen.edits.iter().any(|edit| matches!(edit, TimelineEdit::Clip(_))), "the edge press trims the clip: {:?}", seen.edits);
        assert!(line_events(&seen).is_empty(), "the line under the edge takes nothing");
    }

    // Clicks on the line while not adding are the clip's.
    seen.borrow_mut().edits.clear();
    fixture.click_at(place.at(4.0));
    let picked = seen
        .borrow()
        .edits
        .iter()
        .any(|edit| matches!(edit, TimelineEdit::Select { change: SelectionChange::Set(clips), .. } if clips == &vec![ALPHA]));
    assert!(picked, "a click on the line picks the clip under it");
    secondary_click(&mut fixture, place.at(4.0));
    let menu = seen
        .borrow()
        .edits
        .iter()
        .any(|edit| matches!(edit, TimelineEdit::ContextMenu { target: Some(ContextTarget::Clip(clip)), .. } if *clip == ALPHA));
    assert!(menu, "a secondary click on the line opens the clip's menu");
    assert!(line_events(&seen.borrow()).is_empty(), "neither click is the line's");

    // With the Pen tool a click on the line adds one key on a frame, though each frame runs twice.
    seen.borrow_mut().edits.clear();
    {
        let mut seen = seen.borrow_mut();
        seen.tool = TimelineTool::Pen;
        seen.twice = true;
    }
    fixture.settle();
    let added_at = place.at(4.0) + vec2(3.0, 0.0);
    // Apart from the clicks before, so this one is no double click.
    fixture.advance(1.0);
    fixture.click_at(added_at);
    seen.borrow_mut().twice = false;
    let added = sets(&seen.borrow());
    assert_eq!(added.len(), 1, "one click adds one key, whatever the passes: {added:?}");
    match added.first() {
        Some(ValueLineEdit::AddKey { at, .. }) => {
            assert!(*at > seconds(3.0) && *at < seconds(5.0), "the key is where the click was: {at:?}");
            assert_eq!(FrameRate::FPS_24.snap_nearest(*at), *at, "the added key is on a frame");
        }
        other => panic!("the click adds a key: {other:?}"),
    }
    assert_eq!(model.borrow().keys.len(), 3, "the host applied the added key");

    // Delete removes the key that holds the focus; the click that focused it changed nothing.
    seen.borrow_mut().edits.clear();
    fixture.click_at(place.at(5.0));
    assert!(line_events(&seen.borrow()).is_empty(), "a click on a key with no drag changes nothing");
    fixture.key(Key::Delete, Modifiers::NONE);
    let deleted = sets(&seen.borrow());
    assert!(
        matches!(deleted.as_slice(), [ValueLineEdit::DeleteKey { at, .. }] if *at == seconds(5.0)),
        "Delete removes the focused key: {deleted:?}"
    );
    assert!(model.borrow().keys.iter().all(|key| key.at != seconds(5.0)), "the host removed it");
}

/// The name of the bend handle of the segment between the keys at 3 s and 5 s, the line's second segment.
const BEND_NAME: &str = "Volume bend 2";
/// Where that bend's handle stands: above the line's level.
const BENT: f32 = 0.75;

/// Every edit an event carries: what a gesture began from, proposed, committed or restored, and a set's two sides.
fn carried(event: &EditEvent<ValueLineEdit>) -> Vec<ValueLineEdit> {
    let same = |mixed: &Mixed<ValueLineEdit>| match mixed {
        Mixed::Same(edit) => Some(edit.clone()),
        _ => None,
    };
    match event {
        EditEvent::Begin { before, .. } => same(before).into_iter().collect(),
        EditEvent::Update { value, .. } => vec![value.clone()],
        EditEvent::Commit { before, after, .. } | EditEvent::Set { before, after, .. } => same(before).into_iter().chain([after.clone()]).collect(),
        EditEvent::Cancel { before, .. } => before.as_ref().and_then(same).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// A host can still read the drag of a bend handle after it passes the edge of the line's band.
#[trial]
fn a_bend_drag_reports_travel_beyond_the_lane() {
    let (mut fixture, model, seen) = panel();
    model.borrow_mut().bends = vec![ValueBend::new(1, seconds(4.0), BENT)];
    fixture.settle();
    let handle = fixture.by_label(BEND_NAME).unwrap().rect.center();
    let by = vec2(0.0, -80.0);
    fixture.drag_at(handle, by);
    match committed(&seen.borrow()) {
        Some(ValueLineEdit::Bend { position, travel, .. }) => {
            assert!((position - 1.0).abs() < 0.001, "the normalized level stops at the lane");
            assert!((travel - by.y).abs() < 0.01, "the pointer continued past it: {travel}");
        }
        other => panic!("a drag on the handle commits a bend: {other:?}"),
    }
}

/// A bend handle's drag is one gesture of the bend alone: every edit it carries is the bend of its segment, never a key
/// or the level, and an upward drag commits a higher bend. Escape ends a second drag with the bend where it was. A line
/// without bends shows no handle.
#[trial]
fn a_bend_drag_moves_no_key_and_reports_its_segment() {
    let (mut fixture, model, seen) = panel();
    assert!(fixture.by_label(BEND_NAME).is_none(), "a line without bends shows no bend handle");
    model.borrow_mut().bends = vec![ValueBend::new(1, seconds(4.0), BENT)];
    fixture.settle();
    let place = Place::of(&fixture);
    let handle = fixture.by_label(BEND_NAME).expect("the bend's handle is shown").rect.center();
    assert!(handle.y < place.line_y, "premise: the handle stands above the line: {handle:?}, line at {}", place.line_y);

    seen.borrow_mut().edits.clear();
    fixture.drag_at(handle, vec2(0.0, -8.0));
    {
        let seen = seen.borrow();
        let events = line_events(&seen);
        let begun = events.iter().filter(|(_, event)| matches!(event, EditEvent::Begin { .. })).count();
        assert_eq!(begun, 1, "the drag is one gesture: {events:?}");
        let ids: Vec<_> = events.iter().filter_map(|(_, event)| event.id()).collect();
        assert!(ids.windows(2).all(|pair| pair[0] == pair[1]), "every event belongs to the one gesture: {events:?}");
        assert!(events.iter().all(|(owner, _)| *owner == LineOwner::Clip(ALPHA)), "the clip's line reports");
        let edits: Vec<ValueLineEdit> = events.iter().flat_map(|(_, event)| carried(event)).collect();
        assert!(
            edits.iter().all(|edit| matches!(edit, ValueLineEdit::Bend { segment: 1, .. })),
            "every edit is the bend of its segment, no key or level: {edits:?}"
        );
        match committed(&seen) {
            Some(ValueLineEdit::Bend { segment, position, .. }) => {
                assert_eq!(segment, 1, "the commit names the bend's segment");
                assert!(position > BENT, "dragging up raises the bend: {position}");
            }
            other => panic!("a drag on the handle commits a bend: {other:?}"),
        }
    }

    // Escape during a second drag ends it with the bend where it was.
    seen.borrow_mut().edits.clear();
    fixture.drag_hold_at(handle, vec2(0.0, -8.0));
    assert!(updates(&seen.borrow()) > 0, "premise: the second drag runs");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.release_at(handle + vec2(0.0, -8.0));
    let restored = line_events(&seen.borrow()).into_iter().find_map(|(_, event)| match event {
        EditEvent::Cancel { reason, before, .. } => Some((reason, before)),
        _ => None,
    });
    match restored {
        Some((CancelReason::Escape, Some(Mixed::Same(ValueLineEdit::Bend { segment: 1, position, .. })))) => {
            assert_eq!(position, BENT, "Escape restores the bend where it was");
        }
        other => panic!("Escape cancels the bend drag: {other:?}"),
    }
    assert!(committed(&seen.borrow()).is_none(), "the release after Escape commits nothing");
}

/// The clip of the tool lane runs from 1 s to 7 s, its line at the level with keys at 3 s and 5 s.
const LANE_START: f64 = 1.0;
const LANE_END: f64 = 7.0;

/// What the tool lane reports and keeps: the tool its line takes, the keys the host keeps selected, and the line's
/// edits and selection changes.
#[derive(Default)]
struct ToolSeen {
    inset: bool,
    tool: ValueTool,
    selected: Vec<usize>,
    edits: Vec<EditEvent<ValueLineEdit>>,
    picks: Vec<SelectionChange<usize>>,
    /// Every frame runs two passes: the second gets none of the frame's input.
    twice: bool,
}

/// A clip lane shown on its own with the clip's volume line under the tool `ToolSeen::tool`; the host applies the
/// line's selection changes to `ToolSeen::selected`.
fn tool_lane() -> (Fixture, Rc<RefCell<ToolSeen>>) {
    let seen = Rc::new(RefCell::new(ToolSeen::default()));
    let shown = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut seen = shown.borrow_mut();
        if seen.twice && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the frame runs twice");
        }
        let clip = ClipInfo {
            id: ALPHA,
            track: A1,
            range: TimeRange::from_bounds(seconds(LANE_START), seconds(LANE_END)),
            name: "alpha",
            label: None,
            enabled: true,
            source: None,
            ..Default::default()
        };
        let points = [(seconds(LANE_START), LEVEL), (seconds(3.0), LEVEL), (seconds(5.0), LEVEL), (seconds(LANE_END), LEVEL)];
        let keys = [ValueKey::new(seconds(3.0), LEVEL), ValueKey::new(seconds(5.0), LEVEL)];
        let (tool, selected) = (seen.tool, seen.selected.clone());
        let line_of = |id: ClipId| (id == ALPHA).then(|| ValueLineInfo::new(&points, &keys, "lane.clip.1.volume").name("Volume").selected(&selected));
        let view = Bind::given(TimeView::new(Tick::ZERO, POINTS_PER_SECOND));
        let out = TimelineView::new("Timeline", view, TimeFormat::timecode(FrameRate::FPS_24), seconds(10.0))
            .strip()
            .show(ui, |ui, _| ClipLane::new(std::slice::from_ref(&clip)).lines(&line_of, None).inset_lines(seen.inset).line_tool(tool).show(ui));
        let Some(out) = out.inner else { return };
        seen.edits.extend(out.events.line.map(|(_, edit)| edit));
        if let Some((_, change)) = out.events.line_select {
            match &change {
                SelectionChange::Set(keys) => seen.selected = keys.clone(),
                SelectionChange::Clear => seen.selected.clear(),
                _ => {}
            }
            seen.picks.push(change);
        }
    });
    fixture.room(vec2(900.0, 160.0)).settle();
    (fixture, seen)
}

/// The point at `at` seconds and `position` on a clip line's surface `surface`, which spans the clip's time over the
/// line's band.
fn on_surface(surface: Rect, at: f64, position: f32) -> Pos2 {
    let share = ((at - LANE_START) / (LANE_END - LANE_START)) as f32;
    pos2(surface.left() + share * surface.width(), surface.bottom() - position * surface.height())
}

/// The visible line surface and the level under the pointer use the same vertical insets.
#[trial]
fn a_value_line_inset_keeps_the_whole_scale_inside_the_lane() {
    let (mut fixture, seen) = tool_lane();
    seen.borrow_mut().tool = ValueTool::Line;
    fixture.settle();
    let full = fixture.by_label("Volume").unwrap().rect;
    seen.borrow_mut().inset = true;
    fixture.settle();
    let inner = fixture.by_label("Volume").unwrap().rect;
    assert!(inner.top() > full.top() && inner.bottom() < full.bottom());
    let from = on_surface(inner, 2.0, 0.9);
    let to = on_surface(inner, 4.0, 0.1);
    fixture.drag_at(from, to - from);
    let seen = seen.borrow();
    let stroke = seen
        .edits
        .iter()
        .find_map(|event| match event {
            EditEvent::Commit { after: ValueLineEdit::Stroke { points, .. }, .. } => Some(points),
            _ => None,
        })
        .expect("the line took the drag");
    assert!(stroke.first().is_some_and(|(_, start)| *start > 0.85) && stroke.last().is_some_and(|(_, end)| *end < 0.15));
}

/// The Line tool's drag is one gesture whose every update and commit hold two points, the press point and the
/// pointer, frame-snapped; its click with no drag is a one-point stroke. The Select tool's drag off the keys sweeps a
/// box whose release reports the keys inside it as one change, and with Shift the box's keys join the selection; its
/// drag of an unselected key picks the key and reports the key's place in that pick.
#[trial]
fn a_line_tool_stroke_has_two_points_and_a_select_box_picks_the_keys_it_covers() {
    let (mut fixture, seen) = tool_lane();
    seen.borrow_mut().tool = ValueTool::Line;
    fixture.settle();
    let surface = fixture.by_label("Volume").expect("the line's surface is named as the line").rect;

    // From high at 2 s to low at 4 s: across the key at 3 s, pressed off the keys and the line.
    let (from, to) = (on_surface(surface, 2.0, 0.85), on_surface(surface, 4.0, 0.15));
    fixture.drag_at(from, to - from);
    {
        let seen = seen.borrow();
        let begun = seen.edits.iter().filter(|event| matches!(event, EditEvent::Begin { .. })).count();
        assert_eq!(begun, 1, "one stroke is one gesture: {:?}", seen.edits);
        let edits: Vec<ValueLineEdit> = seen.edits.iter().flat_map(carried).collect();
        assert!(edits.iter().all(|edit| matches!(edit, ValueLineEdit::Stroke { .. })), "the stroke moves no key or level: {edits:?}");
        let two_points = seen.edits.iter().all(|event| match event {
            EditEvent::Update { value: ValueLineEdit::Stroke { points, .. }, .. } => points.len() == 2,
            _ => true,
        });
        assert!(two_points, "every update carries the press point and the pointer: {:?}", seen.edits);
        let last = seen.edits.iter().rev().find_map(|event| match event {
            EditEvent::Commit { after, .. } => Some(after.clone()),
            _ => None,
        });
        match last {
            Some(ValueLineEdit::Stroke { points, .. }) => {
                let [(start, high), (end, low)] = points.as_slice() else { panic!("a Line stroke is two points: {points:?}") };
                assert!(*start < seconds(3.0) && *end > seconds(3.0), "the stroke runs from the press across to the release: {points:?}");
                assert!(*high > LEVEL && *low < LEVEL, "it starts above the level and ends under it: {points:?}");
                assert_eq!(FrameRate::FPS_24.snap_nearest(*start), *start, "the press point lands on a frame");
                assert_eq!(FrameRate::FPS_24.snap_nearest(*end), *end, "the end lands on a frame");
            }
            other => panic!("the drag commits a stroke: {other:?}"),
        }
    }

    // From here each frame runs a second pass, which gets no input: a click and a box still report once.
    {
        let mut seen = seen.borrow_mut();
        seen.edits.clear();
        seen.twice = true;
    }
    fixture.click_at(from);
    {
        let seen = seen.borrow();
        let one_point = matches!(
            seen.edits.as_slice(),
            [EditEvent::Set { after: ValueLineEdit::Stroke { points, .. }, .. }] if points.len() == 1
        );
        assert!(one_point, "a click with no drag is one one-point stroke, whatever the passes: {:?}", seen.edits);
    }

    {
        let mut seen = seen.borrow_mut();
        seen.edits.clear();
        seen.tool = ValueTool::Select;
    }
    fixture.settle();
    // A box around the key at 3 s alone.
    let corner = on_surface(surface, 2.5, 0.95);
    fixture.drag_at(corner, on_surface(surface, 3.5, 0.05) - corner);
    assert_eq!(seen.borrow().picks, vec![SelectionChange::Set(vec![0])], "the box picks the key it covers, once");
    assert!(seen.borrow().edits.is_empty(), "a box sweep edits nothing: {:?}", seen.borrow().edits);
    seen.borrow_mut().twice = false;

    // With Shift, a box around the key at 5 s adds it.
    seen.borrow_mut().picks.clear();
    fixture.hold(Modifiers::SHIFT);
    let corner = on_surface(surface, 4.5, 0.95);
    fixture.drag_at(corner, on_surface(surface, 5.5, 0.05) - corner);
    fixture.hold(Modifiers::NONE);
    assert_eq!(seen.borrow().picks, vec![SelectionChange::Set(vec![0, 1])], "with Shift the box's key joins the selection");

    // A drag of a key the selection lacks picks it first, alone, and moves it as the new selection's first key.
    {
        let mut seen = seen.borrow_mut();
        seen.picks.clear();
        seen.edits.clear();
        seen.selected.clear();
    }
    let key = on_surface(surface, 5.0, LEVEL);
    fixture.drag_at(key, on_surface(surface, 5.5, LEVEL) - key);
    let seen = seen.borrow();
    assert_eq!(seen.picks, vec![SelectionChange::Set(vec![1])], "the drag picks the unselected key it holds");
    let held: Vec<usize> = seen
        .edits
        .iter()
        .flat_map(carried)
        .filter_map(|edit| match edit {
            ValueLineEdit::MoveKey { index, .. } => Some(index),
            _ => None,
        })
        .collect();
    assert!(!held.is_empty() && held.iter().all(|&index| index == 0), "the move names the key's place in the new selection: {:?}", seen.edits);
}

/// Regression: an audio clip edited on samples starts or ends between two frames, and a Pen click within half a frame of
/// that end rounded the key to the frame outside the line, where the host hides it: the clip turned animated with no key
/// to see or remove. The key lands on a frame inside the line, whether the click is on a clip's line, off it on the
/// clip's body or name band, or in a track line's band. With a key on that frame already, the click adds nothing.
#[trial]
fn a_pen_click_near_a_line_end_between_frames_adds_its_key_on_the_line() {
    let rate = FrameRate::FPS_24;
    let frame = rate.tick_of(1);
    // Both ends between frames: 0.4 of a frame and 6.6 frames after the clip's start.
    let first = seconds(CLIP_START) + Tick(frame.0 * 2 / 5);
    let last = seconds(CLIP_START) + Tick(frame.0 * 33 / 5);
    // Zoomed in to tens of points a frame, so a click lands within a part of one.
    let points_per_second = POINTS_PER_SECOND * 40.0;
    // The first and last frames inside the line, where a case already holds its keys.
    let taken = [seconds(CLIP_START) + frame, seconds(CLIP_START) + Tick(frame.0 * 6)];
    for on_track in [false, true] {
        for occupied in [false, true] {
            let (mut fixture, model, seen) = panel();
            seen.borrow_mut().tool = TimelineTool::Pen;
            {
                let mut model = model.borrow_mut();
                model.on_track = on_track;
                // tall enough for a name band above the line's band
                model.height = Some(90.0);
                model.view = TimeView::new(seconds(CLIP_START - 0.05), points_per_second);
                model.keys = if occupied { taken.map(|at| ValueKey::new(at, LEVEL)).to_vec() } else { Vec::new() };
                model.points = std::iter::once((first, LEVEL))
                    .chain(model.keys.iter().map(|key| (key.at, key.position)))
                    .chain(std::iter::once((last, LEVEL)))
                    .collect();
            }
            // the zoom eases in: let it finish before the click is aimed
            fixture.settle().advance(1.0).settle();
            let clip = fixture.by_label("alpha").expect("the clip is in view").rect;
            // where the line is drawn, from its first point to its last
            let line = fixture.by_label(if on_track { "Track volume" } else { "Volume" }).expect("the line is shown").rect;
            let line_y = line.center().y;
            // on the line, above it on the body, and (a clip's line) on the clip's name band
            let mut heights = vec![line_y, (clip.top() + line_y) / 2.0];
            if !on_track {
                heights.push(clip.top() + 2.0);
            }
            // A twentieth of a frame inside each end, where the nearest frame lies outside the line.
            for inside in [first + Tick(frame.0 / 20), last - Tick(frame.0 / 20)] {
                for &y in &heights {
                    let points = model.borrow().points.clone();
                    let keys = model.borrow().keys.clone();
                    seen.borrow_mut().edits.clear();
                    let share = ((inside - first).seconds() / (last - first).seconds()) as f32;
                    // apart from the click before, so the two are no double click
                    fixture.advance(1.0);
                    fixture.click_at(pos2(line.left() + share * line.width(), y));
                    let case = format!("track {on_track}, height {y}, click at {inside:?}");
                    match sets(&seen.borrow()).as_slice() {
                        [] if occupied => {}
                        [ValueLineEdit::AddKey { at, position, .. }] if !occupied => {
                            // above the line's band, so on the name band: the key is at the top
                            if !on_track && y < clip.top() + 4.0 {
                                assert!(*position >= 1.0, "{case}: a name band click adds at the top: {position}");
                            }
                            assert!(*at >= first && *at <= last, "{case}: the key is on the line, {first:?} to {last:?}: {at:?}");
                            assert_eq!(rate.snap_nearest(*at), *at, "{case}: the key is on a frame: {at:?}");
                        }
                        other => panic!("{case}, occupied {occupied}: {other:?}"),
                    }
                    // the next click meets the same line
                    let mut model = model.borrow_mut();
                    model.points = points;
                    model.keys = keys;
                }
            }
        }
    }
}

/// Regression: a track's line is hit a few points past its end, and a track takes keys there. A Pen click on the line's
/// height just past the end adds its key past the end, as a click above it in the lane does, not on the end.
#[trial]
fn a_pen_click_just_past_a_track_lines_end_adds_its_key_past_the_end() {
    let (mut fixture, model, seen) = panel();
    model.borrow_mut().on_track = true;
    seen.borrow_mut().tool = TimelineTool::Pen;
    fixture.settle();
    let line = fixture.by_label("Track volume").expect("the track's line is shown").rect;
    fixture.click_at(pos2(line.right() + 3.0, line.center().y));
    match sets(&seen.borrow()).as_slice() {
        [ValueLineEdit::AddKey { at, .. }] => assert!(*at > seconds(CLIP_END), "the key is past the line's end: {at:?}"),
        other => panic!("one click past the end adds one key: {other:?}"),
    }
}

/// The painted shapes in order, one by one.
fn painted(shapes: &[Shape]) -> Vec<Shape> {
    let each = |shape: &Shape| match shape {
        Shape::Vec(children) => painted(children),
        shape => vec![shape.clone()],
    };
    shapes.iter().flat_map(each).collect()
}

/// The music clip has a vivid title but a muted body. Its curve must read over the body in either theme.
#[trial]
fn a_music_clips_value_line_contrasts_with_its_preview() {
    use craft_theme::{Contrast, Mode, Rgba, ThemeId, contrast_ratio, non_text_contrast_min, over};
    use craft_timeline::ui::TimelineLook;

    for (mode, enabled) in [(Mode::Light, true), (Mode::Light, false), (Mode::Dark, true), (Mode::Dark, false)] {
        let (mut fixture, model, _) = panel();
        model.borrow_mut().height = Some(100.0);
        model.borrow_mut().enabled = enabled;
        fixture.root_value(TimelineLook::Music).theme_id(ThemeId::parse("craft.studio").unwrap()).theme(mode, Contrast::Standard).settle();
        let place = Place::of(&fixture);
        let middle = place.at(4.0);
        let shapes = painted(&fixture.frame_shapes());
        let mut background = None;
        let mut curve = None;
        for shape in &shapes {
            match shape {
                Shape::Rect(face) if face.rect.contains(middle) => {
                    let fill = Rgba::from(face.fill);
                    background = if fill.a() == 255 { Some(fill) } else { background.map(|base| over(fill, base)) };
                }
                Shape::Path(path) if !path.closed && shape.visual_bounding_rect().expand(0.5).contains(middle) => {
                    let egui::epaint::ColorMode::Solid(ink) = path.stroke.color else { continue };
                    curve = Some((ink, background));
                }
                _ => {}
            }
        }
        let (ink, body) = curve.expect("the curve crosses the clip between its keys");
        let body = body.expect("the clip is opaque beneath the curve");
        let ratio = contrast_ratio(over(Rgba::from(ink), body), body);
        assert!(ratio >= non_text_contrast_min(Contrast::Standard), "{mode:?} music clip (enabled={enabled}) curve contrast is {ratio:.2}:1");
    }
}

/// A clip over another hides that one's line with it, as a clip dragged over it does: the line is painted before the clip
/// on top is.
#[trial]
fn a_clip_over_another_hides_its_line() {
    let (mut fixture, model, _) = panel();
    let line = Place::of(&fixture).line_y;
    model.borrow_mut().over = Some((3.5, 4.5));
    fixture.settle();
    let over = fixture.by_label("beta").expect("the clip on top is in view").rect;
    let shapes = painted(&fixture.frame_shapes());
    let crosses = |shape: &Shape| {
        let rect = shape.visual_bounding_rect();
        rect.height() < over.height() / 4.0 && rect.y_range().contains(line) && rect.x_range().contains(over.center().x)
    };
    let on_top = shapes
        .iter()
        .rposition(|shape| matches!(shape, Shape::Rect(face) if face.fill != Color32::TRANSPARENT && face.rect.contains_rect(over.shrink(1.0))));
    let under = shapes.iter().rposition(crosses);
    assert!(under.is_some(), "premise: the line runs under the clip");
    assert!(under < on_top, "the line is painted before the clip that lies on it: {under:?} {on_top:?}");
}

/// A key at a clip's end shows whole over a clip that only starts there.
#[trial]
fn a_key_at_a_clips_end_shows_over_the_next_clip() {
    let (mut fixture, model, _) = panel();
    model.borrow_mut().keys.push(ValueKey::new(seconds(CLIP_END), LEVEL));
    model.borrow_mut().redraw();
    model.borrow_mut().over = Some((CLIP_END, CLIP_END + 2.0));
    fixture.settle();
    let next = fixture.by_label("beta").expect("the next clip is in view").rect;
    let shapes = painted(&fixture.frame_shapes());
    let face = shapes
        .iter()
        .rposition(|shape| matches!(shape, Shape::Rect(face) if face.fill != Color32::TRANSPARENT && face.rect.contains_rect(next.shrink(1.0))));
    let key = shapes.iter().rposition(|shape| {
        let rect = shape.visual_bounding_rect();
        let (width, middle) = (rect.width(), (rect.center().x - next.left()).abs());
        middle < 1.0 && width > 4.0 && width < next.width() / 2.0
    });
    assert!(key.is_some() && face.is_some(), "premise: the key and the next clip are painted: {key:?} {face:?}");
    assert!(key > face, "the key is painted after the clip it reaches over: {key:?} {face:?}");
}

/// A key at a clip's end shows whole over a clip that starts there, also when a clip listed between them lies on the
/// first clip, which paints that clip's line before it.
#[trial]
fn a_key_at_a_covered_clips_end_shows_over_the_next_clip() {
    let (mut fixture, model, _) = panel();
    model.borrow_mut().keys.push(ValueKey::new(seconds(CLIP_END), LEVEL));
    model.borrow_mut().redraw();
    model.borrow_mut().over = Some((3.5, 4.5));
    model.borrow_mut().next = Some((CLIP_END, CLIP_END + 2.0));
    fixture.settle();
    let next = fixture.by_label("gamma").expect("the next clip is in view").rect;
    let shapes = painted(&fixture.frame_shapes());
    let face = shapes
        .iter()
        .rposition(|shape| matches!(shape, Shape::Rect(face) if face.fill != Color32::TRANSPARENT && face.rect.contains_rect(next.shrink(1.0))));
    let key = shapes.iter().rposition(|shape| {
        let rect = shape.visual_bounding_rect();
        let (width, middle) = (rect.width(), (rect.center().x - next.left()).abs());
        middle < 1.0 && width > 4.0 && width < next.width() / 2.0
    });
    assert!(key.is_some() && face.is_some(), "premise: the key and the next clip are painted: {key:?} {face:?}");
    assert!(key > face, "the key is painted after the clip it reaches over: {key:?} {face:?}");
}

#[trial]
fn modifier_click_on_a_clip_line_adds_one_key_without_selecting_the_clip() {
    for modifier in [Modifiers::ALT, Modifiers::COMMAND] {
        let (mut fixture, model, seen) = panel();
        let place = Place::of(&fixture);
        seen.borrow_mut().twice = true;
        fixture.hold(modifier).click_at(place.at(4.0) + vec2(3.0, 0.0));
        let edits = sets(&seen.borrow());
        match edits.as_slice() {
            [ValueLineEdit::AddKey { at, position, .. }] => {
                assert!(*at > seconds(3.0) && *at < seconds(5.0));
                assert_eq!(FrameRate::FPS_24.snap_nearest(*at), *at);
                assert!((*position - LEVEL).abs() < 0.001);
            }
            other => panic!("{modifier:?} click adds one key: {other:?}"),
        }
        assert!(model.borrow().selection.is_empty());
        assert_eq!(model.borrow().keys.len(), 3);
    }
}

#[trial]
fn modifier_drag_on_a_clip_line_still_moves_the_level() {
    for modifier in [Modifiers::ALT, Modifiers::COMMAND] {
        let (mut fixture, model, seen) = panel();
        let place = Place::of(&fixture);
        fixture.hold(modifier).drag_at(place.at(4.0), vec2(0.0, -10.0));
        assert!(matches!(committed(&seen.borrow()), Some(ValueLineEdit::Level { position, .. }) if position > LEVEL));
        assert_eq!(model.borrow().keys.len(), 2);
    }
}

#[trial]
fn a_click_beside_a_key_does_not_add_a_second_key_on_the_same_frame() {
    let (mut fixture, _, seen) = panel_at(TimeView::new(seconds(2.9), 2400.0));
    let key = fixture.by_label("Volume 00:00:03:00").expect("first key in view").rect.center();
    // At 24 fps a frame spans 100 points. Miss the key handle but snap back to its frame.
    fixture.hold(Modifiers::ALT).click_at(key + vec2(24.0, 0.0));
    assert!(sets(&seen.borrow()).is_empty(), "occupied frame: {:?}", sets(&seen.borrow()));
    fixture.hold(Modifiers::COMMAND).click_at(key + vec2(100.0, 0.0));
    let edits = sets(&seen.borrow());
    assert!(matches!(edits.as_slice(), [ValueLineEdit::AddKey { at, .. }] if *at == seconds(3.0) + FrameRate::FPS_24.tick_of(1)), "{edits:?}");
}

#[trial]
fn a_pen_click_beside_a_track_key_does_not_add_a_second_key_on_the_same_frame() {
    let (mut fixture, model, seen) = panel_at(TimeView::new(seconds(6.9), 2400.0));
    // Past the clip, where the track's band takes the click.
    model.borrow_mut().keys.push(ValueKey::new(seconds(7.0), LEVEL));
    model.borrow_mut().redraw();
    model.borrow_mut().on_track = true;
    seen.borrow_mut().tool = TimelineTool::Pen;
    fixture.settle();
    let key = fixture.by_label("Track volume 00:00:07:00").expect("the track key in view").rect.center();
    // At 24 fps a frame spans 100 points. Miss the key handle and the line but snap back to the key's frame.
    fixture.click_at(key + vec2(24.0, -8.0));
    assert!(sets(&seen.borrow()).is_empty(), "occupied frame: {:?}", sets(&seen.borrow()));
    fixture.click_at(key + vec2(100.0, -8.0));
    let edits = sets(&seen.borrow());
    assert!(matches!(edits.as_slice(), [ValueLineEdit::AddKey { at, .. }] if *at == seconds(7.0) + FrameRate::FPS_24.tick_of(1)), "{edits:?}");
    assert_eq!(model.borrow().keys.len(), 4);
}

/// A slow drag smaller than slop moves a bend and a key by the drag, also from beside their middles, where a click does
/// nothing, a slow one included; a slow click on the line beside them is the clip's and moves no level.
#[trial]
fn a_slow_press_drags_a_bend_and_a_key_and_clicks_the_line() {
    let (mut fixture, model, seen) = panel();
    model.borrow_mut().bends = vec![ValueBend::new(1, seconds(4.0), BENT)];
    fixture.settle();
    let place = Place::of(&fixture);
    let bend = fixture.by_label(BEND_NAME).expect("the bend's handle").center();
    let by = vec2(2.0, 2.0);
    let mut still = Vec::new();
    for (at, what) in [(bend, "bend"), (place.at(3.0), "key")] {
        seen.borrow_mut().edits.clear();
        fixture.advance(1.0).drag_at(at, by).settle();
        assert!(line_events(&seen.borrow()).is_empty(), "{what}: a click changes nothing");
        fixture.advance(1.0).drag_slowly_at(at, by).settle();
        let moved = match committed(&seen.borrow()) {
            Some(ValueLineEdit::Bend { travel, .. }) => what == "bend" && travel != 0.0,
            Some(ValueLineEdit::MoveKey { position, .. }) => what == "key" && position < LEVEL,
            _ => false,
        };
        if !moved {
            still.push((what, line_events(&seen.borrow())));
        }
    }
    assert!(still.is_empty(), "a slow small drag moves both: {still:?}");
    let slowly = |what: &str, off: egui::Vec2, by: egui::Vec2| {
        let (mut fixture, model, seen) = panel();
        model.borrow_mut().bends = vec![ValueBend::new(1, seconds(4.0), BENT)];
        fixture.settle();
        let at = if what == "bend" { fixture.by_label(BEND_NAME).expect("the bend's handle").center() } else { Place::of(&fixture).at(3.0) };
        seen.borrow_mut().edits.clear();
        fixture.drag_slowly_at(at + off, by).settle();
        assert_eq!(by == egui::Vec2::ZERO, line_events(&seen.borrow()).is_empty(), "{what}: only a drag edits: {:?}", line_events(&seen.borrow()));
        match committed(&seen.borrow()) {
            Some(ValueLineEdit::Bend { position, .. } | ValueLineEdit::MoveKey { position, .. }) => Some(position),
            _ => None,
        }
    };
    let (off, drift) = (vec2(0.0, 2.5), vec2(0.0, 1.0));
    for what in ["bend", "key"] {
        assert_eq!(slowly(what, off, egui::Vec2::ZERO), None, "{what}: a slow click changes nothing");
        let (centred, beside) = (slowly(what, egui::Vec2::ZERO, drift).expect("a move"), slowly(what, off, drift).expect("a move"));
        assert!((centred - beside).abs() < 1e-3, "{what}: it moves by the drift alone: {beside}, {centred} from its middle");
    }
    model.borrow_mut().bends.clear();
    fixture.settle();
    seen.borrow_mut().edits.clear();
    fixture.drag_slowly_at(place.at(4.5), by).settle();
    assert!(line_events(&seen.borrow()).is_empty(), "a slow click moves no level");
    assert_eq!(model.borrow().selection, [ALPHA], "it selects the clip");
}
