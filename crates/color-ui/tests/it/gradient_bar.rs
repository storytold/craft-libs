//! The gradient stop bar: the stop rules and the default sampler, then the editor by pointer, keys, fields and
//! AccessKit.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::EditEvent;
use craft_color_ui::ui::gradient::stops::{AltDrop, StopRules, nudge_midpoint, sample};
use craft_color_ui::ui::gradient::{ColorStop, GradientEditor, GradientRamp, GradientStops, OpacityStop};
use craft_color_ui::ui::gradient::{StopDrop, StopFields, StopRef, StopRow, StopRows};
use craft_theme::{Contrast, Mode, Srgba};
use craft_ui::contract::{Bind, Role};
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, access, trial};
use egui::{Color32, Event, Key, Modifiers, Rect, Shape, TextureId, Vec2, pos2, vec2};

const RED: Srgba = Srgba::rgb(1.0, 0.0, 0.0);
const BLUE: Srgba = Srgba::rgb(0.0, 0.0, 1.0);

#[trial]
fn a_diagonal_ramp_covers_a_rect_with_equal_colour_along_each_contour() {
    let rect = Rect::from_min_size(pos2(-10.0, 20.0), vec2(80.0, 32.0));
    let mesh = GradientRamp::diagonal_mesh(rect, &[(0.0, Srgba::BLACK), (1.0, Srgba::WHITE)]).unwrap();
    assert_eq!(mesh.vertices.first().unwrap().pos, rect.left_top());
    assert_eq!(mesh.vertices.last().unwrap().pos, rect.right_bottom());
    let (pairs, remainder) = mesh.vertices.as_chunks::<2>();
    assert!(remainder.is_empty());
    for [a, b] in pairs {
        assert_eq!(a.color, b.color);
        for vertex in [a, b] {
            let at = ((vertex.pos.x - rect.left()) / rect.width() + (vertex.pos.y - rect.top()) / rect.height()) * 0.5;
            assert!((f32::from(vertex.color.r()) - at * 255.0).abs() <= 1.0);
        }
    }
    let middle: Vec<_> = mesh.vertices.iter().filter(|v| v.pos == rect.right_top() || v.pos == rect.left_bottom()).collect();
    assert_eq!(middle.len(), 2);
    assert_eq!(middle[0].color, middle[1].color);
    let (triangles, remainder) = mesh.indices.as_chunks::<3>();
    assert!(remainder.is_empty());
    let area: f32 = triangles
        .iter()
        .map(|[a, b, c]| {
            let (a, b, c) = (mesh.vertices[*a as usize].pos, mesh.vertices[*b as usize].pos, mesh.vertices[*c as usize].pos);
            let (ab, ac) = (b - a, c - a);
            (ab.x * ac.y - ab.y * ac.x).abs() * 0.5
        })
        .sum();
    assert!((area - rect.area()).abs() < 0.01, "the bands must cover the rectangle without gaps");
}

#[trial]
fn a_diagonal_ramp_keeps_held_ends_premultiplied_colour_and_hard_steps() {
    let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(64.0, 64.0));
    let transparent_red = Srgba::new(1.0, 0.0, 0.0, 0.0);
    let colors = [(0.125, transparent_red), (0.5, BLUE), (0.5, Srgba::WHITE), (0.875, Srgba::WHITE)];
    let mesh = GradientRamp::diagonal_mesh(rect, &colors).unwrap();
    assert_eq!(mesh.vertices.first().unwrap().color, Color32::TRANSPARENT);
    assert_eq!(mesh.vertices.last().unwrap().color, Color32::WHITE);
    let hard_step: Vec<_> = mesh.vertices.iter().filter(|v| v.pos == rect.right_top()).map(|v| v.color).collect();
    assert_eq!(hard_step, [Color32::BLUE, Color32::WHITE]);
    for vertex in &mesh.vertices {
        let at = ((vertex.pos.x - rect.left()) / rect.width() + (vertex.pos.y - rect.top()) / rect.height()) * 0.5;
        if at < 0.5 {
            assert_eq!(vertex.color.r(), 0, "hidden transparent red cannot bleed into blue");
            assert_eq!(vertex.color.b(), vertex.color.a());
        }
    }
}

#[trial]
fn a_diagonal_ramp_refuses_invalid_geometry_and_missing_stops() {
    let colors = [(0.0, Srgba::BLACK), (1.0, Srgba::WHITE)];
    let point = pos2(10.0, 20.0);
    let rect = Rect::from_min_size(point, vec2(64.0, 64.0));
    assert!(GradientRamp::diagonal_mesh(rect, &[]).is_none());
    assert!(GradientRamp::diagonal_mesh(rect, &[(f32::NAN, Srgba::BLACK)]).is_none());
    assert!(GradientRamp::diagonal_mesh(Rect::from_min_max(point, point), &colors).is_none());
    assert!(GradientRamp::diagonal_mesh(Rect::from_min_max(point, pos2(f32::NAN, 64.0)), &colors).is_none());
    assert!(GradientRamp::diagonal_mesh(Rect::from_min_max(pos2(-f32::MAX, 0.0), pos2(f32::MAX, 1.0)), &colors).is_none());
}

fn red_to_blue() -> GradientStops {
    GradientStops::new(vec![ColorStop::new(0.0, RED).with_tag(7), ColorStop::new(1.0, BLUE).with_tag(9)])
}

fn close(a: Srgba, b: Srgba) -> bool {
    [a.r - b.r, a.g - b.g, a.b - b.b, a.a - b.a].iter().all(|d| d.abs() < 1e-5)
}

#[trial]
fn the_default_sampler_bends_each_segment_to_its_midpoint_and_splits_alpha_by_layout() {
    let mut stops = red_to_blue();
    stops.color[0].midpoint = 0.25;
    let half = sample(&stops, StopRows::Split, 0.25);
    assert!(close(half, Srgba::rgb(0.5, 0.0, 0.5)), "{half:?}");
    assert!(close(sample(&stops, StopRows::Split, -1.0), RED) && close(sample(&stops, StopRows::Split, 2.0), BLUE));

    // Split: alpha from the opacity stops, the colours' own ignored.
    stops.color[0].color.a = 0.0;
    stops.opacity = vec![OpacityStop::new(0.0, 0.0), OpacityStop::new(1.0, 1.0)];
    assert!((sample(&stops, StopRows::Split, 0.5).a - 0.5).abs() < 1e-5);
    stops.opacity.clear();
    assert_eq!(sample(&stops, StopRows::Split, 0.0).a, 1.0);
    // Combined: the colours' alpha.
    assert_eq!(sample(&stops, StopRows::Combined, 0.0).a, 0.0);
}

#[trial]
fn a_ramp_draws_the_half_mix_of_a_midpoint_stored_at_the_next_stop() {
    let mut stops = red_to_blue();
    stops.color[0].midpoint = 1.0;
    let colors = GradientRamp::colors(&stops, &|stops: &GradientStops, at: f32| sample(stops, StopRows::Split, at));
    let half: Vec<_> = colors.iter().filter(|(at, _)| (at - 0.99).abs() < 1e-5).collect();
    assert_eq!(half.len(), 1, "one sample where the segment mixes half and half");
    assert!((half[0].1.r - 0.5).abs() < 1e-3 && (half[0].1.b - 0.5).abs() < 1e-3, "{half:?}");

    // A half mix and a nearby stop each have their own sample in either row.
    let mut close_pair = GradientStops::new(vec![ColorStop::new(0.5, RED).with_midpoint(1.0), ColorStop::new(0.505, BLUE)]);
    let assert_near = |stops: &GradientStops, stop: f32, half_mix: f32| {
        let colors = GradientRamp::colors(stops, &|_: &GradientStops, at: f32| Srgba::rgb(at, 0.0, 0.0));
        let samples: Vec<_> = colors.iter().map(|(at, _)| *at).filter(|at| (at - stop).abs() < 1e-3).collect();
        for expected in [stop, half_mix] {
            assert!(samples.iter().any(|at| (at - expected).abs() < 1e-6), "expected a sample at {expected}, found {samples:?}");
        }
    };
    assert_near(&close_pair, 0.505, 0.5 + 0.99 * 0.005);
    close_pair.color[1].location = 1.0;
    close_pair.color[0].location = 0.0;
    close_pair.opacity = vec![OpacityStop::new(0.0, 0.0), OpacityStop::new(0.99005, 1.0), OpacityStop::new(1.0, 0.0)];
    assert_near(&close_pair, 0.99005, 0.99);

    // A sampler of the app's own can turn at the stored midpoint.
    stops.color[0].midpoint = 0.001;
    let colors = GradientRamp::colors(&stops, &|_: &GradientStops, at: f32| Srgba::rgb(at, 0.0, 0.0));
    let turns: Vec<f32> = colors.iter().map(|(at, _)| *at).filter(|at| *at > 0.0 && *at < 0.0125).collect();
    assert_eq!(turns, [0.001, 0.01]);
}

/// What the editor reported, pass by pass.
#[derive(Default)]
struct Seen {
    events: Vec<&'static str>,
    requested: Vec<(usize, Option<Rect>)>,
    dropped: Vec<StopDrop>,
    selected: Option<StopRef>,
}

struct Rig {
    fixture: Fixture,
    stops: Rc<RefCell<GradientStops>>,
    seen: Rc<RefCell<Seen>>,
}

fn kind<T>(event: &EditEvent<T>) -> &'static str {
    match event {
        EditEvent::Begin { .. } => "begin",
        EditEvent::Update { .. } => "update",
        EditEvent::Commit { .. } => "commit",
        EditEvent::Cancel { .. } => "cancel",
        EditEvent::Set { .. } => "set",
        _ => "other",
    }
}

fn rig(start: GradientStops, rules: StopRules, fields: bool) -> Rig {
    rig_below(start, rules, fields, 0.0)
}

/// A rig whose editor sits `above` points down a room tall enough for a drag far above and far below the bar.
fn rig_below(start: GradientStops, rules: StopRules, fields: bool, above: f32) -> Rig {
    let stops = Rc::new(RefCell::new(start));
    let seen = Rc::new(RefCell::new(Seen::default()));
    let (shared, report) = (stops.clone(), seen.clone());
    let mut fixture = Fixture::new(move |ui| {
        ui.add_space(above);
        let mut stops = shared.borrow_mut();
        let out = GradientEditor::new("Gradient", Bind::bound(&mut stops)).rules(rules.clone()).fields(fields).drop_target::<u32>().show(ui);
        let mut seen = report.borrow_mut();
        seen.events.extend(out.edit.events.iter().map(kind));
        seen.requested.extend(out.color_requested.iter().map(|c| (c.index, c.rect)));
        seen.dropped.extend(out.dropped.iter().map(|(place, _)| *place));
        seen.selected = out.selected;
    });
    if above > 0.0 {
        fixture.room(vec2(400.0, 2.0 * above + 300.0));
    }
    fixture.settle();
    Rig { fixture, stops, seen }
}

#[trial]
fn a_held_payload_that_stops_matching_loses_the_gradient_drop_mark() {
    use craft_behavior::IconId;
    use craft_ui::buttons::IconButton;
    use craft_ui::contract::{DragPreview, DropMark, Props as _, Show as _};
    use craft_ui::runtime::drag;
    use craft_ui::testing::pointer;

    let generation = Rc::new(Cell::new(1_u32));
    let dropped = Rc::new(RefCell::new(Vec::new()));
    let (active, reported) = (generation.clone(), dropped.clone());
    let mut stops = red_to_blue();
    let mut fixture = Fixture::new(move |ui| {
        IconButton::new(IconId::new("copy")).label("Source").drag_source(active.get(), DragPreview::None).show(ui);
        let out = GradientEditor::new("Gradient", Bind::bound(&mut stops))
            .fields(false)
            .drop_target_where(|payload: &u32| *payload == active.get())
            .show(ui);
        reported.borrow_mut().extend(out.dropped);
    });
    fixture.settle();
    let from = fixture.by_label("Source").expect("the drag source").center();
    let first = fixture.by_label("Color stop 1 of 2").expect("the first stop").center();
    let last = fixture.by_label("Color stop 2 of 2").expect("the last stop").center();
    let over = first.lerp(last, 0.5);
    fixture.drag_hold_at(from, over - from).settle();
    assert!(matches!(drag::mark(fixture.ctx()), Some(DropMark::Line { .. })), "a matching payload shows the drop line");

    generation.set(2);
    fixture.frame(vec![]).settle();
    assert!(drag::mark(fixture.ctx()).is_none(), "a now-stale payload has no drop line");
    fixture.frame(vec![pointer::release(over)]).settle();
    assert!(dropped.borrow().is_empty(), "a stale release is refused");

    fixture.drag_at(from, over - from).settle();
    assert_eq!(dropped.borrow().as_slice().iter().map(|(_, payload)| *payload).collect::<Vec<_>>(), [2], "the fresh payload still lands");
}

fn three() -> GradientStops {
    GradientStops::new(vec![
        ColorStop::new(0.0, RED).with_tag(1),
        ColorStop::new(0.5, Srgba::BLACK).with_tag(2),
        ColorStop::new(1.0, BLUE).with_tag(3),
    ])
}

impl Rig {
    fn marker(&self, name: &str) -> craft_ui::testing::Target {
        self.fixture.by_label(name).unwrap_or_else(|| panic!("{name} is in the tree"))
    }

    fn tags(&self) -> Vec<u64> {
        self.stops.borrow().color.iter().map(|s| s.tag).collect()
    }
}

/// The host opens its picker where the request came from: under the stop's marker for Enter on it, at the Color well
/// for a click on the well.
#[trial]
fn a_colour_request_carries_the_rect_of_what_asked() {
    let mut rig = rig(three(), StopRules::default(), true);
    let last = rig.marker("Color stop 3 of 3");
    rig.fixture.click(&last).key(Key::Enter, Modifiers::NONE).idle(1);
    let requested = std::mem::take(&mut rig.seen.borrow_mut().requested);
    let Some(&(2, Some(rect))) = requested.last() else { panic!("Enter asks for the last stop's colour at a place: {requested:?}") };
    assert!(rect.x_range().contains(last.center().x), "under the last stop's marker: {rect:?}, marker {:?}", last.rect);
    let well = rig.marker("Color");
    rig.fixture.click(&well).idle(1);
    let requested = std::mem::take(&mut rig.seen.borrow_mut().requested);
    let Some(&(2, Some(rect))) = requested.last() else { panic!("the well asks for the selected stop's colour at a place: {requested:?}") };
    assert!(rect.intersects(well.rect), "at the well: {rect:?}, well {:?}", well.rect);
}

/// A second press on a colour marker requests that stop's picker once, anchored beneath that marker.
#[trial]
fn a_double_click_on_a_colour_stop_requests_its_colour() {
    let mut rig = rig(three(), StopRules::default(), false);
    let marker = rig.marker("Color stop 2 of 3");
    let tag = rig.stops.borrow().color[1].tag;
    rig.fixture.click(&marker).click(&marker).settle();
    let seen = rig.seen.borrow();
    let [(index, Some(rect))] = seen.requested.as_slice() else { panic!("one colour request at its marker: {:?}", seen.requested) };
    let selected = seen.selected.expect("the double-clicked stop is selected");
    assert_eq!(selected, StopRef::Color(*index), "the requested colour belongs to the selected stop");
    assert_eq!(rig.stops.borrow().color[*index].tag, tag, "the requested stop is the one under the pointer");
    assert!(rect.x_range().contains(marker.center().x), "the picker is anchored under the marker");
    assert!(rect.center().y >= marker.rect.top(), "the picker anchor is not above the marker");
}

/// Without the fields, a double click on a color stop opens the editor's own popover only with `color_popover`;
/// without it the request goes to the host alone.
#[trial]
fn a_double_click_without_fields_opens_the_popover_only_with_color_popover() {
    for popover in [false, true] {
        let stops = Rc::new(RefCell::new(three()));
        let requested = Rc::new(RefCell::new(0));
        let (shared, count) = (stops.clone(), requested.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut stops = shared.borrow_mut();
            let out = GradientEditor::new("Gradient", Bind::bound(&mut stops)).fields(false).color_popover(popover).show(ui);
            *count.borrow_mut() += usize::from(out.color_requested.is_some());
        });
        fixture.settle();
        let marker = fixture.by_label("Color stop 2 of 3").expect("the marker is in the tree");
        fixture.click(&marker).click(&marker).settle();
        let shown = fixture.by_label("Stop color").is_some();
        assert_eq!(shown, popover, "the editor's popover shows only with color_popover (color_popover {popover})");
        assert_eq!(*requested.borrow(), usize::from(!popover), "the host is asked only without color_popover (color_popover {popover})");
    }
}

/// The pointer drifting while the second press of a double click is held asks for the stop's color and leaves the
/// stop where it was; the next drag moves it again.
#[trial]
fn a_double_click_that_drifts_requests_the_color_and_leaves_the_stop_in_place() {
    let mut rig = rig(three(), StopRules::default(), false);
    let marker = rig.marker("Color stop 2 of 3");
    let locations = |rig: &Rig| rig.stops.borrow().color.iter().map(|s| s.location).collect::<Vec<_>>();
    let before = locations(&rig);
    rig.seen.borrow_mut().events.clear();
    rig.fixture.click(&marker).drag(&marker, Vec2::new(30.0, 0.0)).settle();
    assert_eq!(rig.seen.borrow().requested.len(), 1, "the second press asks for the color");
    assert_eq!(locations(&rig), before, "the drift moves no stop");
    assert!(rig.seen.borrow().events.is_empty(), "no edit: {:?}", rig.seen.borrow().events);
    rig.fixture.advance(1.0).drag(&marker, Vec2::new(30.0, 0.0)).settle();
    assert!(locations(&rig)[1] > before[1], "a drag of its own moves the stop: {:?}", locations(&rig));
}

#[trial]
fn a_drag_past_a_neighbour_is_one_gesture_and_the_selection_follows_the_stop() {
    let mut rig = rig(three(), StopRules::default(), false);
    let first = rig.marker("Color stop 1 of 3");
    rig.seen.borrow_mut().events.clear();
    rig.fixture.drag(&first, Vec2::new(250.0, 0.0));
    rig.fixture.idle(2);
    assert_eq!(rig.tags(), [2, 1, 3], "the first stop passed the middle one");
    assert_eq!(rig.seen.borrow().selected, Some(StopRef::Color(1)), "the selection followed the dragged stop");
    let events = rig.seen.borrow().events.clone();
    assert_eq!(events.first(), Some(&"begin"));
    assert_eq!(events.iter().filter(|e| **e == "begin").count(), 1, "one gesture");
    assert!(matches!(events.last(), Some(&"commit") | Some(&"set")), "{events:?}");
}

#[trial]
fn an_alt_drag_released_on_another_stop_swaps_their_colours_and_keeps_their_places() {
    // Alt-drags the first stop of `three()` (the first one half transparent) to `share` of the way to the last.
    let alt_drag = |rules: StopRules, share: f32| {
        let mut start = three();
        start.color[0].color.a = 0.5;
        let mut rig = rig(start, rules, false);
        let (from, last) = (rig.marker("Color stop 1 of 3").center(), rig.marker("Color stop 3 of 3").center());
        rig.fixture.hold(Modifiers::ALT);
        rig.seen.borrow_mut().events.clear();
        rig.fixture.drag_at(from, vec2((last.x - from.x) * share, 0.0));
        rig.fixture.hold(Modifiers::NONE);
        rig.fixture.idle(2);
        rig
    };
    let swap = StopRules::new(StopRows::Combined).alt_drop(AltDrop::Swap);

    let rig = alt_drag(swap.clone(), 1.0);
    let stops = rig.stops.borrow().clone();
    assert_eq!(rig.tags(), [3, 2, 1], "the tags went with the colours");
    assert_eq!(stops.color[0].color, Srgba { a: 0.5, ..BLUE }, "the first stop took the blue and kept its alpha");
    assert_eq!(stops.color[2].color, RED, "the last stop took the red and kept its alpha");
    assert_eq!(stops.color.iter().map(|s| s.location).collect::<Vec<_>>(), [0.0, 0.5, 1.0], "the places stay");
    assert_eq!(rig.seen.borrow().selected, Some(StopRef::Color(0)), "the selection stays on the dragged stop");
    let events = rig.seen.borrow().events.clone();
    assert_eq!(events.iter().filter(|e| **e == "begin").count(), 1, "one step: {events:?}");

    // Between stops it copies, and so does the default rule onto a stop.
    assert_eq!(alt_drag(swap, 0.25).tags(), [1, 1, 2, 3], "released between stops it copies");
    assert_eq!(alt_drag(StopRules::new(StopRows::Combined), 1.0).tags(), [1, 2, 3, 1], "under Copy it copies onto the stop");
}

/// Three colour stops (tags 1..=3) and three opacity stops (tags 11..=13).
fn three_and_three() -> GradientStops {
    GradientStops::with_opacity(
        three().color,
        vec![OpacityStop::new(0.0, 1.0).with_tag(11), OpacityStop::new(0.5, 0.5).with_tag(12), OpacityStop::new(1.0, 1.0).with_tag(13)],
    )
}

impl Rig {
    fn opacity_tags(&self) -> Vec<u64> {
        self.stops.borrow().opacity.iter().map(|s| s.tag).collect()
    }
}

#[trial]
fn a_stop_dragged_off_the_bar_comes_off_unless_it_returns_or_is_one_of_the_last_two() {
    // The pointer goes this far past the bar's edge: well beyond the tear-off distance, which is a share of the
    // control height and so of the bar's own height.
    const ABOVE: f32 = 500.0;
    let far = |rig: &Rig| rig.marker("Gradient").rect.height() * 4.0;

    // A colour stop dragged down and released there comes off, in one gesture; the opacity row is untouched.
    let mut rig = rig_below(three_and_three(), StopRules::default(), false, ABOVE);
    let from = rig.marker("Color stop 2 of 3").center();
    let by = vec2(0.0, far(&rig));
    rig.seen.borrow_mut().events.clear();
    rig.fixture.drag_at(from, by);
    rig.fixture.idle(2);
    assert_eq!(rig.tags(), [1, 3], "the dragged colour stop came off");
    assert_eq!(rig.opacity_tags(), [11, 12, 13], "the opacity row kept its stops");
    let events = rig.seen.borrow().events.clone();
    assert_eq!(events.iter().filter(|e| **e == "begin").count(), 1, "one gesture: {events:?}");

    // An opacity stop dragged up off the bar comes off the same way.
    let mut rig = rig_below(three_and_three(), StopRules::default(), false, ABOVE);
    let from = rig.marker("Opacity stop 2 of 3").center();
    let by = vec2(0.0, -far(&rig));
    rig.fixture.drag_at(from, by);
    rig.fixture.idle(2);
    assert_eq!(rig.opacity_tags(), [11, 13], "the dragged opacity stop came off");
    assert_eq!(rig.tags(), [1, 2, 3], "the colour row kept its stops");

    // The release frame decides: a stop taken off the bar and brought back before the release stays.
    let mut rig = rig_below(three_and_three(), StopRules::default(), false, ABOVE);
    let from = rig.marker("Color stop 2 of 3").center();
    let by = vec2(0.0, far(&rig));
    rig.fixture.drag_hold_at(from, by);
    rig.fixture.frame(vec![Event::PointerMoved(from)]);
    rig.fixture.release_at(from);
    rig.fixture.idle(2);
    assert_eq!(rig.tags(), [1, 2, 3], "the stop returned to the bar before the release and stays");

    // At the row's minimum a stop dragged off the bar stays, in both rows.
    let mut rig = rig_below(red_to_blue(), StopRules::default(), false, ABOVE);
    let before = rig.stops.borrow().clone();
    let (down, up) = (rig.marker("Color stop 1 of 2").center(), rig.marker("Opacity stop 1 of 2").center());
    let by = vec2(0.0, far(&rig));
    rig.fixture.drag_at(down, by);
    rig.fixture.drag_at(up, -by);
    rig.fixture.idle(2);
    assert_eq!(*rig.stops.borrow(), before, "the last two stops of a row cannot be torn off");
}

/// Four colour stops, the middle two at the same location: tags 1 at 0, 2 and 3 at 0.5, 4 at 1.
fn tied_in_the_middle() -> GradientStops {
    GradientStops::new(vec![
        ColorStop::new(0.0, RED).with_tag(1),
        ColorStop::new(0.5, Srgba::BLACK).with_tag(2),
        ColorStop::new(0.5, Srgba::BLACK).with_tag(3),
        ColorStop::new(1.0, BLUE).with_tag(4),
    ])
}

#[trial]
fn a_stop_keeps_its_place_among_stops_at_its_location_unless_it_crossed_them() {
    // Drags colour stop `name` to the horizontal position of the tied pair (`share` of the way from the first stop
    // to the last, read from the markers) and returns the tags in order and the selection.
    let drag = |name: &str, share: f32| {
        let mut rig = rig(tied_in_the_middle(), StopRules::default(), false);
        let (first, last) = (rig.marker("Color stop 1 of 4").center().x, rig.marker("Color stop 4 of 4").center().x);
        let from = rig.marker(name).center();
        let by = vec2(first + (last - first) * share - from.x, 0.0);
        rig.fixture.drag_at(from, by);
        rig.fixture.idle(2);
        (rig.tags(), rig.seen.borrow().selected)
    };

    // Moving up onto the tied location, the stop stays before them; moving down onto it, after them.
    assert_eq!(drag("Color stop 1 of 4", 0.5), (vec![1, 2, 3, 4], Some(StopRef::Color(0))), "reached the tie from below");
    assert_eq!(drag("Color stop 4 of 4", 0.5), (vec![1, 2, 3, 4], Some(StopRef::Color(3))), "reached the tie from above");
    // Past the tie it crosses both stops and the selection goes with it.
    assert_eq!(drag("Color stop 1 of 4", 0.75), (vec![2, 3, 1, 4], Some(StopRef::Color(2))), "crossed the tie upward");
    assert_eq!(drag("Color stop 4 of 4", 0.25), (vec![1, 4, 2, 3], Some(StopRef::Color(1))), "crossed the tie downward");
}

#[trial]
fn a_split_bar_holds_its_midpoint_diamonds_inside_its_rect() {
    let rig = rig(red_to_blue(), StopRules::default(), false);
    let bar = rig.marker("Gradient").rect;
    for name in ["Midpoint 1", "Opacity midpoint 1"] {
        let diamond = rig.marker(name).rect;
        assert!(bar.contains_rect(diamond), "{name} {diamond:?} lies inside the bar {bar:?}");
    }
}

/// The vertex colours of a red-to-blue editor's ramp, split into its red and its blue ones: the untextured meshes'
/// vertices of a pure red or blue hue (the markers' tips are meshes too, in theme colours).
fn ramp_ends(enabled: bool) -> (Vec<Color32>, Vec<Color32>) {
    let mut fixture = Fixture::new(move |ui| {
        let mut stops = red_to_blue();
        let _ = GradientEditor::new("Gradient", Bind::bound(&mut stops)).fields(false).enabled(enabled).show(ui);
    });
    fixture.settle();
    let colors: Vec<Color32> = fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            Shape::Mesh(mesh) if mesh.texture_id == TextureId::default() => Some(mesh.vertices.iter().map(|vertex| vertex.color)),
            _ => None,
        })
        .flatten()
        .collect();
    let hue = |keep: fn(Color32) -> bool| colors.iter().copied().filter(|&c| c.a() > 0 && keep(c)).collect::<Vec<_>>();
    (hue(|c| c.r() > 0 && c.g() == 0 && c.b() == 0), hue(|c| c.b() > 0 && c.r() == 0 && c.g() == 0))
}

/// Under `StopFields::Transparency` the selected stop's Transparency is its opacity turned round: a 60 % opaque stop
/// reads 40 % transparent, a transparency set on the slider leaves the stop that much less opaque, and Remove stop
/// takes the stop off.
#[trial]
fn transparency_stop_fields_edit_the_opacity_turned_round_and_remove_the_stop() {
    let start = GradientStops::new(vec![
        ColorStop::new(0.0, Srgba { a: 0.6, ..RED }).with_tag(1),
        ColorStop::new(0.5, Srgba::BLACK).with_tag(2),
        ColorStop::new(1.0, BLUE).with_tag(3),
    ]);
    let stops = Rc::new(RefCell::new(start));
    let shared = stops.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut stops = shared.borrow_mut();
        let _ = GradientEditor::new("Gradient", Bind::bound(&mut stops))
            .rules(StopRules::new(StopRows::Combined))
            .stop_fields(StopFields::Transparency)
            .show(ui);
    });
    fixture.settle();
    assert!(fixture.by_label("Opacity").is_none() && fixture.by_label("Location").is_none(), "no Opacity or Location field");
    assert!(fixture.by_label("Position").is_some(), "the location reads as Position");
    let transparency = fixture.by_label("Transparency").expect("the Transparency slider");
    let shown = fixture.tree().value_of(transparency.node).unwrap_or_default().to_owned();
    assert!(shown.starts_with("40"), "a 60 % opaque stop reads 40 % transparent: {shown:?}");
    fixture.access(AccessActionKind::SetValue(25.0), &transparency).settle();
    let alpha = stops.borrow().color[0].color.a;
    assert!((alpha - 0.75).abs() < 1e-3, "25 % transparent leaves the stop 75 % opaque: {alpha}");
    let remove = fixture.by_label("Remove stop").expect("the Remove stop button");
    fixture.click(&remove).settle();
    assert_eq!(stops.borrow().color.iter().map(|s| s.tag).collect::<Vec<_>>(), vec![2, 3], "Remove stop takes the selected stop off");
}

/// Escape in a number field, a deleted number and Enter in the empty field leave the stops exactly as they were. That
/// holds for a number that the field shows rounded, for a midpoint outside the range of its field and for a gradient
/// without opacity stops. A typed transparency waits for Enter, and Escape during a drag on its slider puts the stops
/// back too.
#[trial]
fn a_number_field_left_without_an_edit_gives_the_stops_back_exactly() {
    const THIRD: f32 = 1.0 / 3.0;
    // The typed location takes the first stop past the second.
    let at_third = GradientStops::new(vec![ColorStop::new(THIRD, RED), ColorStop::new(0.5, Srgba::BLACK), ColorStop::new(1.0, BLUE)]);
    let third_opaque = GradientStops::new(vec![ColorStop::new(0.0, Srgba { a: THIRD, ..RED }), ColorStop::new(1.0, BLUE)]);
    // The midpoint is outside the range that the field sets it in.
    let early = GradientStops::new(vec![ColorStop::new(0.0, RED).with_midpoint(0.25), ColorStop::new(1.0, BLUE)]);
    let (split, combined) = (StopRules::default(), StopRules::new(StopRows::Combined));
    let narrow = StopRules::default().midpoint_range(0.4..=0.6);
    let cases = [
        ("Location", "Color stop 1 of 3", at_third, split.clone(), StopFields::Opacity),
        ("Opacity", "Color stop 1 of 2", third_opaque.clone(), combined.clone(), StopFields::Opacity),
        ("Transparency", "Color stop 1 of 2", third_opaque, combined, StopFields::Transparency),
        // The gradient has no opacity stops of its own, and the bar shows two.
        ("Opacity", "Opacity stop 1 of 2", red_to_blue(), split, StopFields::Opacity),
        ("Midpoint", "Midpoint 1", early, narrow, StopFields::Opacity),
    ];
    for (name, marker, start, rules, fields) in cases {
        let stops = Rc::new(RefCell::new(start.clone()));
        let shared = stops.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut stops = shared.borrow_mut();
            let _ = GradientEditor::new("Gradient", Bind::bound(&mut stops)).rules(rules.clone()).stop_fields(fields).show(ui);
        });
        fixture.settle();
        let target = fixture.by_label(marker).unwrap_or_else(|| panic!("the bar shows {marker}"));
        fixture.click(&target).settle();
        for end in [Key::Escape, Key::Enter] {
            // The slider beside the Transparency field has its name too.
            let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|field| access::name(fixture.tree(), field.node) == Some(name));
            let field = field.unwrap_or_else(|| panic!("{marker} has the number field {name}"));
            fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("60").settle();
            assert_eq!(*stops.borrow() == start, name == "Transparency", "{name} of {marker}: only a typed transparency waits");
            if end == Key::Enter {
                fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
                assert_eq!(*stops.borrow(), start, "{name} of {marker}: the number is deleted");
            }
            fixture.key(end, Modifiers::NONE).settle();
            assert_eq!(*stops.borrow(), start, "{name} of {marker}: {end:?} ends the edit");
        }
        if name == "Transparency" {
            let slider = fixture.by_role(Role::SLIDER).into_iter().find(|slider| access::name(fixture.tree(), slider.node) == Some(name));
            let (from, by) = (slider.expect("the Transparency slider").center(), vec2(20.0, 0.0));
            fixture.drag_hold_at(from, by);
            assert_ne!(*stops.borrow(), start, "the dragged transparency applies");
            fixture.key(Key::Escape, Modifiers::NONE).release_at(from + by).settle();
            assert_eq!(*stops.borrow(), start, "Escape ends the drag");
        }
    }
}

/// Escape or deleting a number restores the field's exact value and preserves the other field's change. Restoring a
/// location also restores the order of stops at that location.
#[trial]
fn a_number_that_is_given_back_keeps_what_another_field_changed() {
    const THIRD: f32 = 1.0 / 3.0;
    let mut start = three();
    start.color[0].location = THIRD;
    start.color[1].location = THIRD;
    start.color[0].color.a = THIRD;

    for (name, typed, other) in [("Opacity", "40", "Location"), ("Location", "60", "Opacity")] {
        for end in [Key::Escape, Key::Enter] {
            let mut rig = rig(start.clone(), StopRules::new(StopRows::Combined), true);
            let (field, other) = (rig.marker(name), rig.marker(other));
            rig.fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
            if name == "Location" {
                assert_eq!(rig.tags(), vec![2, 1, 3], "the typed location moves the stop past its neighbor");
            } else {
                assert_eq!(rig.stops.borrow().color[0].color.a, 0.4, "the typed opacity applies");
            }
            // The step moves the focus to the other field. The focus returns in the same frame, so the typing stays open.
            let back = rig.marker(name);
            let step = access_request_on(AccessActionKind::Increment, &other);
            rig.fixture.frame(vec![step, access_request_on(AccessActionKind::Focus, &back)]).settle();

            let changed = rig.stops.borrow().clone();
            let index = changed.color.iter().position(|stop| stop.tag == 1).expect("the edited stop");
            let expected = if name == "Opacity" {
                assert_ne!(changed.color[index].location, THIRD, "the location increment applies");
                let mut expected = changed;
                expected.color[index].color.a = THIRD;
                expected
            } else {
                assert_ne!(changed.color[index].color.a, THIRD, "the opacity increment applies");
                let mut expected = start.clone();
                expected.color[0].color.a = changed.color[index].color.a;
                expected
            };
            if end == Key::Enter {
                rig.fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
                assert_eq!(*rig.stops.borrow(), expected, "deleting {name} restores its value");
            }
            rig.fixture.key(end, Modifiers::NONE).settle();
            assert_eq!(*rig.stops.borrow(), expected, "{end:?} ends the {name} edit");
        }
    }
}

/// Two number fields of a stop that report in the same pass both change the stop, also when a typed location takes it
/// past its neighbor. Escape then restores only the location.
#[trial]
fn two_number_fields_that_report_in_the_same_pass_both_change_the_stop() {
    let start = GradientStops::new(vec![
        ColorStop::new(0.25, Srgba { a: 0.8, ..RED }).with_tag(1),
        ColorStop::new(0.5, Srgba::BLACK).with_tag(2),
        ColorStop::new(1.0, BLUE).with_tag(3),
    ]);
    // A transparency of 40 % is an opacity of 60 %.
    let layouts = [(StopFields::Opacity, "Location", "Opacity", 0.4), (StopFields::Transparency, "Position", "Transparency", 0.6)];
    for (fields, location, opacity, alpha) in layouts {
        let edits = [(key_press(Key::Backspace, Modifiers::NONE), 0.25), (Event::Text("60".to_owned()), 0.6)];
        for (edit, moved) in edits {
            let case = format!("{location} becomes {moved} while {opacity} is set");
            let stops = Rc::new(RefCell::new(start.clone()));
            let landed = Rc::new(Cell::new(0_usize));
            let (shared, in_pass) = (stops.clone(), landed.clone());
            let mut fixture = Fixture::new(move |ui| {
                let mut stops = shared.borrow_mut();
                let shown =
                    GradientEditor::new("Gradient", Bind::bound(&mut stops)).rules(StopRules::new(StopRows::Combined)).stop_fields(fields).show(ui);
                let count = shown.edit.events.iter().filter(|event| event.landed().is_some()).count();
                in_pass.set(in_pass.get().max(count));
            });
            fixture.settle();
            // The slider and the number field share the Transparency label.
            let field = |fixture: &Fixture, name: &str| {
                let found = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|field| access::name(fixture.tree(), field.node) == Some(name));
                found.unwrap_or_else(|| panic!("the number field {name}"))
            };

            let (typed, other) = (field(&fixture, location), field(&fixture, opacity));
            fixture.click(&typed).key(Key::A, Modifiers::COMMAND).type_text("25").settle();
            assert_eq!(*stops.borrow(), start, "{case}: the typed number is the one from before the typing");
            fixture.key(Key::A, Modifiers::COMMAND);
            let focused = fixture.focused();
            assert!(focused.is_some(), "{case}: the location field has focus");
            let set = access_request_on(AccessActionKind::SetValue(40.0), &other);
            // Setting the other field can move focus. Restore focus to the location field in the same pass.
            let focus = access_request_on(AccessActionKind::Focus, &field(&fixture, location));
            landed.set(0);
            fixture.frame(vec![set, focus, edit]);
            assert!(landed.get() >= 2, "{case}: both fields report in one pass");
            fixture.settle();
            assert_eq!(fixture.focused(), focused, "{case}: the location field keeps focus for Escape");

            let mut expected = start.clone();
            expected.color[0].color.a = alpha;
            let restored = expected.clone();
            expected.color[0].location = moved;
            expected.color.sort_by(|a, b| a.location.total_cmp(&b.location));
            assert_eq!(*stops.borrow(), expected, "{case}: both edits apply");
            fixture.key(Key::Escape, Modifiers::NONE).settle();
            assert_eq!(*stops.borrow(), restored, "{case}: Escape restores the location");
        }
    }
}

/// A number that is being typed stays on its stop when the host selects another stop or removes the first stop.
/// Escape changes no stop, including when both stops show the same number. The next number applies to the selected stop.
#[trial]
fn a_number_being_typed_stays_on_its_stop_when_the_fields_turn_to_another() {
    let start = GradientStops::new(vec![
        ColorStop::new(0.25, Srgba { a: 0.25, ..RED }).with_tag(1),
        ColorStop::new(0.5, Srgba { a: 0.5, ..BLUE }).with_tag(2),
        ColorStop::new(1.0, Srgba::BLACK).with_tag(3),
    ]);
    for (name, fields) in [("Location", StopFields::Opacity), ("Opacity", StopFields::Opacity), ("Transparency", StopFields::Transparency)] {
        for removed in [false, true] {
            let case = format!("{name}, the first stop is removed: {removed}");
            let stops = Rc::new(RefCell::new(start.clone()));
            let selected = Rc::new(RefCell::new(Some(StopRef::Color(0))));
            let (shown, selection) = (stops.clone(), selected.clone());
            let mut fixture = Fixture::new(move |ui| {
                let (mut stops, mut selected) = (shown.borrow_mut(), selection.borrow_mut());
                let _ = GradientEditor::new("Gradient", Bind::bound(&mut *stops))
                    .rules(StopRules::new(StopRows::Combined))
                    .stop_fields(fields)
                    .shared_selection(Bind::bound(&mut *selected))
                    .show(ui);
            });
            fixture.settle();
            let stop = |tag: u64| stops.borrow().color.iter().find(|stop| stop.tag == tag).copied();
            // The slider and the number field share the Transparency label.
            let field = |fixture: &Fixture| {
                let found = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|field| access::name(fixture.tree(), field.node) == Some(name));
                found.unwrap_or_else(|| panic!("the number field {name}"))
            };

            // The second stop has the same number already. A typed transparency waits for Enter, so a drag on its slider
            // is the running edit there.
            let waits = name == "Transparency";
            let mut held = None;
            if waits {
                let slider = fixture.by_role(Role::SLIDER).into_iter().find(|slider| access::name(fixture.tree(), slider.node) == Some(name));
                let (from, by) = (slider.unwrap_or_else(|| panic!("the slider {name}")).center(), vec2(20.0, 0.0));
                fixture.drag_hold_at(from, by);
                held = Some(from + by);
                let dragged = stop(1).expect("the first stop").color.a;
                stops.borrow_mut().color[1].color.a = dragged;
            } else {
                let target = field(&fixture);
                fixture.click(&target).key(Key::A, Modifiers::COMMAND).type_text("50").settle();
            }
            assert_ne!(stop(1), Some(start.color[0]), "{case}: the number applies");
            if removed {
                // The selection keeps its index, which is the second stop's now.
                let gone = stops.borrow_mut().color.remove(0);
                assert_eq!(gone.tag, 1, "{case}: the host removes the first stop");
            } else {
                *selected.borrow_mut() = Some(StopRef::Color(1));
            }
            fixture.settle();

            let turned = stops.borrow().clone();
            fixture.key(Key::Escape, Modifiers::NONE).settle();
            if let Some(at) = held {
                fixture.release_at(at).settle();
            }
            assert_eq!(*stops.borrow(), turned, "{case}: Escape changes no stop");

            let (first, second) = (stop(1), stop(2));
            let target = field(&fixture);
            fixture.click(&target).key(Key::A, Modifiers::COMMAND).type_text("75").settle();
            if waits {
                fixture.key(Key::Enter, Modifiers::NONE).settle();
            }
            assert_eq!(stop(1), first, "{case}: the first stop stays as it is");
            assert_ne!(stop(2), second, "{case}: the second stop gets the next number");
        }
    }
}

/// A disabled editor paints its ramp, data painted with its content painter, dimmer than an enabled one, and the
/// ramp's two ends keep their hues.
#[trial]
fn a_disabled_editor_dims_its_ramp_and_keeps_its_hues() {
    let strongest = |colors: &[Color32]| colors.iter().map(|c| c.a()).max();
    let (red, blue) = ramp_ends(true);
    let (dim_red, dim_blue) = ramp_ends(false);
    assert!(strongest(&red).is_some() && strongest(&blue).is_some(), "the enabled ramp paints its red and blue ends");
    assert!(strongest(&dim_red) < strongest(&red), "the disabled ramp's red {dim_red:?} is dimmer than the enabled {red:?}");
    assert!(strongest(&dim_blue) < strongest(&blue), "the disabled ramp's blue {dim_blue:?} is dimmer than the enabled {blue:?}");
    assert!(!dim_red.is_empty() && !dim_blue.is_empty(), "the disabled ramp keeps a red and a blue end");
}

/// A midpoint moves by a finite step alone, and not where its diamond already is at the end.
#[trial]
fn a_midpoint_takes_no_step_that_moves_nothing() {
    let after = |start: f32, by: f32| {
        let mut stops = red_to_blue();
        stops.color[0].midpoint = start;
        let rules = StopRules::default().midpoint_range(0.0..=1.0);
        nudge_midpoint(&stops, StopRow::Color, 0, by, &rules).map(|(stops, _)| stops.color[0].midpoint)
    };
    assert_eq!([f32::INFINITY, f32::NEG_INFINITY, f32::NAN].map(|by| after(0.25, by)), [None; 3]);
    assert_eq!(after(0.25, 0.25), Some(0.5));
    assert_eq!([after(1.0, 0.01), after(0.0, -0.01)], [None; 2]);
}

/// The edge of a disabled editor's ramp is a broken line at high contrast, and a whole one at standard contrast.
#[trial]
fn a_disabled_editor_has_a_broken_ramp_edge_at_high_contrast() {
    let lines = |enabled: bool, contrast: Contrast| {
        let mut fixture = Fixture::new(move |ui| {
            let mut stops = red_to_blue();
            let _ = GradientEditor::new("Gradient", Bind::bound(&mut stops)).fields(false).enabled(enabled).show(ui);
        });
        fixture.theme(Mode::Dark, contrast).settle();
        fixture.frame_shapes().iter().filter(|shape| matches!(shape, Shape::Path(path) if !path.closed && path.points.len() == 2)).count()
    };
    let whole = lines(true, Contrast::High);
    assert!(lines(false, Contrast::High) > whole + 4, "a dash along every side of the ramp at least");
    assert_eq!(lines(false, Contrast::Standard), lines(true, Contrast::Standard));
}
