//! The gradient stop bar: the stop rules and the default sampler, then the editor by pointer, keys, fields and
//! AccessKit.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::EditEvent;
use craft_color_ui::ui::gradient::stops::{AltDrop, StopRules, sample};
use craft_color_ui::ui::gradient::{ColorStop, GradientEditor, GradientRamp, GradientStops, OpacityStop, StopDrop, StopFields, StopRef, StopRows};
use craft_theme::Srgba;
use craft_ui::contract::Bind;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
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

    // Opacity only: black at the opacity stops' alpha, with colour stops that nothing shows and without any.
    let faded = vec![OpacityStop::new(0.0, 1.0).with_midpoint(0.25), OpacityStop::new(1.0, 0.0)];
    for color in [red_to_blue().color, Vec::new()] {
        let half = sample(&GradientStops::with_opacity(color, faded.clone()), StopRows::OpacityOnly, 0.25);
        assert!(close(half, Srgba { a: 0.5, ..Srgba::BLACK }), "{half:?}");
    }
}

/// What the editor reported, pass by pass.
#[derive(Default)]
struct Seen {
    events: Vec<&'static str>,
    requested: Vec<(usize, Option<Rect>)>,
    dropped: Vec<StopDrop>,
    selected: Option<StopRef>,
    refused: usize,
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
        seen.refused += usize::from(out.removal_refused);
    });
    if above > 0.0 {
        fixture.room(vec2(400.0, 2.0 * above + 300.0));
    }
    fixture.settle();
    Rig { fixture, stops, seen }
}

#[trial]
fn a_held_payload_that_stops_matching_loses_the_gradient_drop_mark() {
    use std::cell::Cell;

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
    assert_eq!(rig.seen.borrow().refused, 2, "each refused tear-off is reported once");

    // Delete on a stop of a row at its minimum is refused and reported too.
    // A fresh editor, so Tab enters the bar whatever the drags left focused.
    let mut rig = rig_below(before.clone(), StopRules::default(), false, 0.0);
    rig.fixture.key(Key::Tab, Modifiers::NONE).settle();
    rig.fixture.key(Key::Delete, Modifiers::NONE).settle();
    assert_eq!(*rig.stops.borrow(), before, "Delete keeps the last two");
    assert_eq!(rig.seen.borrow().refused, 1, "the refused Delete is reported");
}

#[trial]
fn an_empty_opacity_list_shows_two_stops_and_is_written_out_by_the_first_edit() {
    let mut rig = rig(GradientStops::default(), StopRules::new(StopRows::OpacityOnly), false);
    assert!(rig.fixture.by_label("Opacity stop 2 of 2").is_some(), "the two stops an empty list stands for");
    rig.fixture.key(Key::Tab, Modifiers::NONE).settle();
    rig.fixture.key(Key::Delete, Modifiers::NONE).settle();
    assert!(rig.stops.borrow().opacity.is_empty(), "a refused Delete writes nothing");
    rig.fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    let opacity = rig.stops.borrow().opacity.clone();
    assert_eq!(opacity.len(), 2, "both stops are written out: {opacity:?}");
    assert!(opacity[0].location > 0.0, "the first stop moved: {opacity:?}");
    assert_eq!(opacity[1], OpacityStop::new(1.0, 1.0), "the other stop is as shown");
}

/// A colour stop that was selected when its row goes away leaves the first opacity stop selected.
#[trial]
fn a_selection_on_a_row_that_goes_away_moves_to_the_first_stop_shown() {
    let rows = Rc::new(std::cell::Cell::new(StopRows::Split));
    let selected = Rc::new(std::cell::Cell::new(None));
    let (shown, report) = (rows.clone(), selected.clone());
    let mut stops = three_and_three();
    let mut fixture = Fixture::new(move |ui| {
        let out = GradientEditor::new("Gradient", Bind::bound(&mut stops)).rules(StopRules::new(shown.get())).fields(false).show(ui);
        report.set(out.selected);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::Insert, Modifiers::NONE).settle();
    assert!(matches!(selected.get(), Some(StopRef::Color(_))), "{:?}", selected.get());
    rows.set(StopRows::OpacityOnly);
    fixture.settle();
    assert_eq!(selected.get(), Some(StopRef::Opacity(0)));
}

#[trial]
fn without_opacity_midpoints_only_the_colour_row_has_diamonds() {
    let mut stops = three_and_three();
    let mut fixture = Fixture::new(move |ui| {
        let _ = GradientEditor::new("Gradient", Bind::bound(&mut stops)).opacity_midpoints(false).show(ui);
    });
    fixture.settle();
    assert!(fixture.by_label("Opacity stop 2 of 3").is_some() && fixture.by_label("Midpoint 1").is_some());
    assert!(fixture.by_label("Opacity midpoint 1").is_none(), "no diamond in the opacity row");
}

/// A fade from opaque to clear with `color` stops, which `StopRows::OpacityOnly` neither shows nor edits.
fn fade_out(color: Vec<ColorStop>) -> GradientStops {
    GradientStops::with_opacity(color, vec![OpacityStop::new(0.0, 1.0).with_tag(11), OpacityStop::new(1.0, 0.0).with_tag(12)])
}

/// Under `StopRows::OpacityOnly` the pointer adds, moves and tears off opacity stops and drags their midpoints, and
/// colour stops the value holds never show and never change.
#[trial]
fn an_opacity_only_bar_edits_its_opacity_stops_by_pointer_and_leaves_the_colours() {
    let rules = StopRules::new(StopRows::OpacityOnly);
    let mut rig = rig_below(fade_out(three().color), rules, true, 500.0);
    let opacity = |rig: &Rig| rig.stops.borrow().opacity.clone();
    let no_colours = |rig: &Rig| {
        for name in ["Color stop 1 of 3", "Midpoint 1", "Color"] {
            assert!(rig.fixture.by_label(name).is_none(), "{name} does not show");
        }
        assert_eq!(rig.stops.borrow().color, three().color, "the colour stops are as they were");
    };
    no_colours(&rig);
    let (first, last) = (rig.marker("Opacity stop 1 of 2").center(), rig.marker("Opacity stop 2 of 2").center());
    assert!(first.y > rig.marker("Opacity midpoint 1").center().y, "the stops hang below the ramp, the midpoints stand above it");

    // A click between the stops, below the ramp, adds one with the opacity the ramp has there.
    rig.fixture.click_at(first.lerp(last, 0.5)).settle();
    let added = opacity(&rig);
    assert_eq!(added.len(), 3);
    assert!(added[1].opacity < added[0].opacity && added[1].opacity > added[2].opacity, "between its neighbours: {added:?}");
    assert_eq!(rig.seen.borrow().selected, Some(StopRef::Opacity(1)), "the new stop is selected");
    no_colours(&rig);

    // Its fields set its opacity.
    let field = rig.marker("Opacity");
    rig.fixture.access(AccessActionKind::SetValue(90.0), &field).settle();
    assert!(opacity(&rig)[1].opacity > added[1].opacity, "the Opacity field edits the selected stop");

    // Dragged past the last stop it changes places with it and stays selected.
    let step = (last.x - first.x) * 0.25;
    let (middle, end) = (rig.marker("Opacity stop 2 of 3"), rig.marker("Opacity stop 3 of 3"));
    rig.fixture.drag(&end, vec2(-step, 0.0)).settle();
    rig.fixture.drag(&middle, vec2(2.0 * step, 0.0)).settle();
    assert_eq!(rig.opacity_tags(), [11, 12, 0], "the added stop passed the last one");
    assert_eq!(rig.seen.borrow().selected, Some(StopRef::Opacity(2)));

    let diamond = rig.marker("Opacity midpoint 1");
    rig.fixture.drag(&diamond, vec2(-step, 0.0)).settle();
    assert!(opacity(&rig)[0].midpoint < 0.5, "the diamond moved towards the first stop");
    no_colours(&rig);

    // Off the bar a stop comes off, until two are left.
    let off = vec2(0.0, rig.marker("Gradient").rect.height() * 4.0);
    let stop = rig.marker("Opacity stop 2 of 3");
    rig.fixture.drag(&stop, off).settle();
    assert_eq!(rig.opacity_tags(), [11, 0], "the dragged stop came off");
    let before = opacity(&rig);
    assert_eq!(rig.seen.borrow().refused, 0, "nothing was refused so far");
    let stop = rig.marker("Opacity stop 2 of 2");
    rig.fixture.drag(&stop, off).settle();
    assert_eq!(opacity(&rig), before, "the last two stay");
    assert_eq!(rig.seen.borrow().refused, 1, "the refusal is reported once, not on every frame of the drag");
    no_colours(&rig);
}

/// The whole keyboard path of an opacity-only editor: Tab lands on the first stop without a selection from the host,
/// the keys add, move, pick and remove, and Enter goes to the stop's fields, from which Tab goes on.
#[trial]
fn an_opacity_only_bar_is_edited_by_keyboard_alone() {
    let mut rig = rig(fade_out(Vec::new()), StopRules::new(StopRows::OpacityOnly), true);
    let press = |rig: &mut Rig, key: Key, modifiers: Modifiers| {
        rig.fixture.key(key, modifiers).settle();
    };
    let on = |rig: &Rig, name: &str| assert_eq!(rig.fixture.tree().focused_key(), rig.marker(name).node, "focus is on {name}");
    let opacity = |rig: &Rig| rig.stops.borrow().opacity.clone();

    press(&mut rig, Key::Tab, Modifiers::NONE);
    on(&rig, "Opacity stop 1 of 2");
    press(&mut rig, Key::Insert, Modifiers::NONE);
    on(&rig, "Opacity stop 2 of 3");
    let added = opacity(&rig)[1];
    assert!(added.location > 0.0 && added.location < 1.0 && added.opacity > 0.0 && added.opacity < 1.0, "halfway: {added:?}");

    press(&mut rig, Key::ArrowRight, Modifiers::NONE);
    let near = opacity(&rig)[1].location;
    press(&mut rig, Key::ArrowRight, Modifiers::SHIFT);
    let far = opacity(&rig)[1].location;
    assert!(near > added.location && far - near > near - added.location, "Right moves the stop, Shift+Right farther: {near} {far}");

    press(&mut rig, Key::Plus, Modifiers::NONE);
    on(&rig, "Opacity midpoint 2");
    press(&mut rig, Key::ArrowLeft, Modifiers::NONE);
    assert!(opacity(&rig)[1].midpoint < 0.5, "Left moves the midpoint");
    press(&mut rig, Key::Minus, Modifiers::NONE);
    on(&rig, "Opacity stop 2 of 3");

    press(&mut rig, Key::Delete, Modifiers::NONE);
    assert_eq!(rig.opacity_tags(), [11, 12], "Delete removes the added stop");
    assert_eq!(rig.seen.borrow().refused, 0, "a removal is no refusal");
    press(&mut rig, Key::Delete, Modifiers::NONE);
    assert_eq!(rig.opacity_tags(), [11, 12], "and keeps the last two");
    assert_eq!(rig.seen.borrow().refused, 1, "the refused Delete is reported");

    press(&mut rig, Key::Enter, Modifiers::NONE);
    on(&rig, "Opacity");
    press(&mut rig, Key::Tab, Modifiers::NONE);
    on(&rig, "Location");
    assert!(rig.stops.borrow().color.is_empty(), "no edit makes a colour stop");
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

#[trial]
fn without_opacity_midpoints_an_opacity_only_bar_has_no_diamonds() {
    let mut stops = three_and_three();
    let mut fixture = Fixture::new(move |ui| {
        let _ =
            GradientEditor::new("Gradient", Bind::bound(&mut stops)).rules(StopRules::new(StopRows::OpacityOnly)).opacity_midpoints(false).show(ui);
    });
    fixture.settle();
    assert!(fixture.by_label("Opacity stop 2 of 3").is_some());
    assert!(fixture.by_label("Opacity midpoint 1").is_none());
}

#[trial]
fn a_drop_on_an_opacity_only_bar_reports_a_location_over_a_hidden_colour_stop() {
    use craft_behavior::IconId;
    use craft_ui::buttons::IconButton;
    use craft_ui::contract::{DragPreview, Props as _, Show as _};

    let dropped = Rc::new(RefCell::new(Vec::new()));
    let reported = dropped.clone();
    let mut stops = three_and_three();
    let mut fixture = Fixture::new(move |ui| {
        IconButton::new(IconId::new("copy")).label("Source").drag_source(7_u32, DragPreview::None).show(ui);
        let out = GradientEditor::new("Gradient", Bind::bound(&mut stops)).rules(StopRules::new(StopRows::OpacityOnly)).drop_target::<u32>().show(ui);
        reported.borrow_mut().extend(out.dropped.map(|(place, _)| place));
    });
    fixture.settle();
    let from = fixture.by_label("Source").expect("the drag source").center();
    let to = fixture.by_label("Opacity stop 2 of 3").expect("over the hidden colour stop at 50 %").center();
    fixture.drag_at(from, to - from).settle();
    assert!(matches!(dropped.borrow().as_slice(), [StopDrop::At(at)] if (at - 0.5).abs() < 0.01), "{:?}", dropped.borrow());
}
