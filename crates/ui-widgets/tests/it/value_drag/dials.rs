//! `AngleDial` points at the pointer in its orientation and steps round or against the ends of its range;
//! `PointPicker` sets the point under a press in the press pass, moves one axis per arrow key, pages y and takes x to
//! its edges.

use craft_behavior::Mixed;
use craft_ui::contract::{Bind, ContainerProps, EditResponse, Props as _, Show as _, ShowContainer as _};
use craft_ui::testing::{EditKind, Fixture, Story, StoryData, StoryOutput, trial};
use craft_ui::value_drag::{AngleDial, DialDrag, DialDragAxes, DialDragModifiers, DialTravel, PointDrag, PointMark, PointPicker, PointPickerLeast};
use craft_ui_test_kit::body::Slab;
use egui::{Key, Modifiers, Ui, Vec2};

fn at_turn_end(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    AngleDial::new(data.bind("angle", 180.0)).label("Angle").show(ui).into()
}

fn quarter_end(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    AngleDial::new(data.bind("angle", 90.0)).range(0.0..=90.0).label("Angle").show(ui).into()
}

fn quarter_end_wrapping(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    AngleDial::new(data.bind("angle", 90.0)).range(0.0..=90.0).wrap(true).label("Angle").show(ui).into()
}

/// A pointing dial over one turn, away from the value it resets to.
fn pointing_with_reset(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    AngleDial::new(data.bind("angle", 120.0).reset(0.0)).label("Angle").show(ui).into()
}

fn shown(show: fn(&mut Ui, &mut StoryData) -> StoryOutput) -> Fixture {
    let mut fixture = Fixture::story(&Story::new("dials", show));
    fixture.settle();
    fixture
}

fn angle(fixture: &Fixture) -> f64 {
    *fixture.data().value("angle", f64::NAN)
}

fn key(fixture: &mut Fixture, key: Key, modifiers: Modifiers) {
    fixture.key(key, modifiers);
    fixture.idle(2);
}

fn focused(show: fn(&mut Ui, &mut StoryData) -> StoryOutput) -> Fixture {
    let mut fixture = shown(show);
    key(&mut fixture, Key::Tab, Modifiers::NONE);
    fixture
}

#[trial]
fn a_dial_wraps_round_a_turn_and_stops_at_the_ends_of_a_narrower_range() {
    let mut turn = focused(at_turn_end);
    key(&mut turn, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(angle(&turn), -179.0, "one step past 180 continues from -180 by the overshoot");

    let mut stops = focused(quarter_end);
    key(&mut stops, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(angle(&stops), 90.0);

    let mut wraps = focused(quarter_end_wrapping);
    key(&mut wraps, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(angle(&wraps), 1.0, "a range that wraps by choice continues from its start");

    key(&mut stops, Key::Home, Modifiers::NONE);
    assert_eq!(angle(&stops), 0.0, "Home goes to the start of a range that does not wrap");
    key(&mut stops, Key::End, Modifiers::NONE);
    assert_eq!(angle(&stops), 90.0, "End goes to its end");

    // The ends of a range that wraps are one place on the circle, so neither key has one end to go to.
    for (mut dial, which) in [(wraps, "a range that wraps by choice"), (turn, "a one-turn dial")] {
        let before = angle(&dial);
        key(&mut dial, Key::Home, Modifiers::NONE);
        assert_eq!(angle(&dial), before, "Home leaves {which} where it is");
        key(&mut dial, Key::End, Modifiers::NONE);
        assert_eq!(angle(&dial), before, "End leaves {which} where it is");
    }
}

#[trial]
fn larger_keyboard_steps_preserve_a_dials_fine_grid_and_start_at_the_current_value() {
    let mut dial = focused(|ui, data| {
        AngleDial::new(data.bind("angle", 3.0)).label("Tuning").range(0.0..=2400.0).step(1.0).key_step(2.3).drag(DialDrag::Relative).show(ui).into()
    });
    let start = angle(&dial);
    key(&mut dial, Key::ArrowUp, Modifiers::NONE);
    let regular = angle(&dial) - start;
    key(&mut dial, Key::ArrowDown, Modifiers::NONE);
    assert_eq!(angle(&dial), start, "the arrow round trip keeps an off-increment starting value");
    key(&mut dial, Key::ArrowUp, Modifiers::ALT);
    let fine = angle(&dial) - start;
    assert!(fine >= 1.0 && fine < regular, "fine input must move by at least one grid step");
    assert_eq!(fine.fract(), 0.0, "fine steps still land on a whole tuning unit");
    let node = dial.by_label("Tuning").expect("the dial").node;
    assert_eq!(dial.tree().numeric_of(node).and_then(|n| n.step), Some(regular));
}

#[trial]
fn shift_can_fine_tune_a_dial_without_changing_its_page_step() {
    let mut dial = focused(|ui, data| {
        AngleDial::new(data.bind("angle", 603.0))
            .label("Tuning")
            .range(0.0..=2400.0)
            .step(1.0)
            .key_step(24.0)
            .drag(DialDrag::Relative)
            .shift_fine_arrows(true)
            .show(ui)
            .into()
    });
    let start = angle(&dial);
    key(&mut dial, Key::ArrowUp, Modifiers::SHIFT);
    let fine = angle(&dial) - start;
    key(&mut dial, Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(angle(&dial), start, "Alt reverses a Shift step");
    key(&mut dial, Key::ArrowRight, Modifiers::SHIFT);
    assert_eq!(angle(&dial) - start, fine, "Shift also fine-tunes horizontal arrows");
    key(&mut dial, Key::ArrowDown, Modifiers::SHIFT);
    assert_eq!(angle(&dial), start);
    key(&mut dial, Key::ArrowUp, Modifiers::NONE);
    let regular = angle(&dial) - start;
    assert!(fine > 0.0 && fine < regular);
    key(&mut dial, Key::ArrowDown, Modifiers::SHIFT | Modifiers::ALT);
    assert_eq!(angle(&dial), start, "the two modifiers still cancel");
    key(&mut dial, Key::PageUp, Modifiers::NONE);
    assert!(angle(&dial) - start > regular, "Page Up still takes a large step");
}

#[trial]
fn fine_dial_arrows_keep_home_and_end_distinct_from_large_command_steps() {
    use craft_host::target::Os;
    for os in [Os::Mac, Os::Linux, Os::Windows] {
        let mut dial = shown(|ui, data| {
            AngleDial::new(data.bind("angle", 0.5))
                .label("Pitch")
                .range(0.0..=1.0)
                .step(0.001)
                .key_step(0.01)
                .drag(DialDrag::Relative)
                .shift_fine_arrows(true)
                .show(ui)
                .into()
        });
        dial.os(os).settle();
        key(&mut dial, Key::Tab, Modifiers::NONE);
        let start = angle(&dial);
        key(&mut dial, Key::PageUp, Modifiers::NONE);
        let page = angle(&dial);
        assert!(page > start);
        for (lower, raise) in [(Key::ArrowDown, Key::ArrowUp), (Key::ArrowLeft, Key::ArrowRight)] {
            key(&mut dial, lower, Modifiers::COMMAND);
            assert_eq!(angle(&dial), start, "{os:?} {lower:?} reverses one page");
            key(&mut dial, raise, Modifiers::COMMAND);
            assert_eq!(angle(&dial), page, "{os:?} {raise:?} moves one page");
        }
        key(&mut dial, Key::End, Modifiers::NONE);
        assert!(angle(&dial) > page);
        key(&mut dial, Key::Home, Modifiers::NONE);
        assert!(angle(&dial) < start);
    }
}

/// A fixed angular Page step sent a normalized pan dial straight to its end. Relative dials use their own
/// coarse step across different scales, while a pointing dial still pages by an octant.
#[trial]
fn page_keys_follow_a_relative_dials_scale_and_a_pointing_dials_angle() {
    for (name, min, max, step) in [("Pan", -1.0, 1.0, 0.01), ("MIDI", 0.0, 1.0, 1.0 / 127.0), ("Plugin", 0.0, 1000.0, 1.0)] {
        let mut value = 0.0;
        let mut fixture = Fixture::new(move |ui| {
            AngleDial::new(Bind::bound(&mut value)).label(name).range(min..=max).step(step).drag(DialDrag::Relative).sweep(135.0).show(ui);
        });
        fixture.settle();
        key(&mut fixture, Key::Tab, Modifiers::NONE);
        let node = fixture.by_label(name).expect("the dial").node;
        let read = |fixture: &Fixture| fixture.tree().numeric_of(node).and_then(|n| n.value).expect("the dial's value");
        let start = read(&fixture);
        key(&mut fixture, Key::PageUp, Modifiers::NONE);
        let raised = read(&fixture);
        assert!(raised > start + step && raised < max, "{name} should move several steps and leave room to turn further: {raised}");
        key(&mut fixture, Key::PageDown, Modifiers::NONE);
        assert_eq!(read(&fixture), start, "{name} pages back to its starting value");
        key(&mut fixture, Key::ArrowUp, Modifiers::SHIFT);
        assert_eq!(read(&fixture), raised, "{name} pages by its coarse step");
    }

    let mut dial = focused(quarter_end);
    let quarter = angle(&dial);
    key(&mut dial, Key::PageDown, Modifiers::NONE);
    assert_eq!(angle(&dial), quarter / 2.0, "one Page step bisects a quarter turn");
}

/// A double click away from the centre resets a pointing dial: the first click points the needle, and the second is
/// the pipeline's reset, which that click's release must not overwrite with the pointed angle. The suite's reset case
/// clicks the centre, the dial's dead zone, where a release points nowhere and so never reaches that rule.
#[trial]
fn a_double_click_off_centre_resets_a_point_dial_to_its_reset_value() {
    let mut fixture = shown(pointing_with_reset);
    let face = fixture.by_label("Angle").expect("the dial").rect;
    let up = face.center() - Vec2::new(0.0, face.height() * 0.3);
    edits(&mut fixture);
    fixture.click_at(up);
    assert_eq!(angle(&fixture), 90.0, "one click points the needle up");
    edits(&mut fixture);
    fixture.click_at(up);
    let second = edits(&mut fixture);
    assert_eq!(second.iter().filter(|kind| **kind == EditKind::Set).count(), 1, "the second click is one edit: {second:?}");
    assert_eq!(angle(&fixture), 0.0, "the double click ends at the reset value, not the pointed one");
}

#[trial]
fn a_normalized_dial_reports_a_value_inside_a_near_turn_range() {
    let max = 359.9999999995;
    let mut fixture = Fixture::new(move |ui| {
        AngleDial::new(craft_ui::contract::Bind::given(359.99999999975)).range(0.0..=max).normalize_display(true).label("Angle").show(ui);
    });
    fixture.settle();
    let dial = fixture.by_label("Angle").expect("the dial");
    let value = fixture.tree().numeric_of(dial.node).and_then(|numeric| numeric.value).expect("the dial value");
    assert!((0.0..=max).contains(&value));
}

fn point(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let start = [Mixed::Same(50.0), Mixed::Same(50.0)];
    PointPicker::new(data.bind("point", start), 0.0..=100.0, 0.0..=100.0).step(1.0).label("Point").show(ui).into()
}

fn edits(fixture: &mut Fixture) -> Vec<EditKind> {
    fixture.take_outputs().into_iter().flat_map(|output| output.edits).collect()
}

/// An absolute value drag (`Cx::follow_press`): a press held still puts the point under the pointer in the press
/// pass, the release commits that gesture as one edit, and Escape before the release goes back to the start.
#[trial]
fn a_press_on_the_well_sets_the_point_before_any_drag_and_the_release_commits_it() {
    let mut fixture = shown(point);
    let well = fixture.by_label("Point").expect("the picker").rect;
    let quarter = well.min + well.size() * 0.25;
    edits(&mut fixture);
    fixture.drag_hold_at(quarter, Vec2::ZERO);
    let held = edits(&mut fixture);
    assert!(held.contains(&EditKind::Begin) && held.contains(&EditKind::Update), "the press proposes the point: {held:?}");
    assert!(!held.contains(&EditKind::Commit), "the press held still commits nothing yet");
    fixture.release_at(quarter);
    assert_eq!(edits(&mut fixture), vec![EditKind::Commit]);
    assert_eq!(*fixture.data().value("point", [Mixed::Mixed; 2]), [Mixed::Same(25.0), Mixed::Same(25.0)]);

    fixture.drag_hold_at(well.max - well.size() * 0.25, Vec2::ZERO);
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.release_at(well.max - well.size() * 0.25);
    assert_eq!(*fixture.data().value("point", [Mixed::Mixed; 2]), [Mixed::Same(25.0), Mixed::Same(25.0)], "Escape restores the start");
}

fn marked_point(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let start = [Mixed::Same(50.0), Mixed::Same(50.0)];
    PointPicker::new(data.bind("point", start), 0.0..=100.0, 0.0..=100.0)
        .step(10.0)
        .mark(PointMark::Ring)
        .mark_at_pointer(true)
        .label("Point")
        .show(ui)
        .into()
}

/// The centre of the picker's ring mark in `well`.
fn ring(fixture: &mut Fixture, well: egui::Rect) -> egui::Pos2 {
    fixture
        .frame_shapes()
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Circle(circle) if circle.stroke.width > 0.0 && well.expand(0.5).contains(circle.center) => Some(circle.center),
            _ => None,
        })
        .expect("the picker's ring")
}

/// A drag that Escape cancels leaves no pointer mark behind: the ring goes back to the restored value, not to the
/// point the cancelled drag reached.
#[trial]
fn a_cancelled_drag_does_not_mark_the_point_it_reached() {
    let mut fixture = shown(marked_point);
    let well = fixture.by_label("Point").expect("the picker").rect;
    let picked = well.min + well.size() * 0.23;
    fixture.drag_hold_at(picked, Vec2::ZERO);
    fixture.release_at(picked);
    fixture.settle();
    assert!(ring(&mut fixture, well).distance(picked) <= 1.0, "a committed pick is marked at the pointer");
    let reached = well.min + well.size() * 0.67;
    fixture.drag_hold_at(reached, Vec2::ZERO);
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.release_at(reached);
    fixture.settle();
    assert!(ring(&mut fixture, well).distance(reached) > 1.0, "the cancelled drag's point is not marked");
}

/// Page Up and Page Down move the point a tenth of the height and back; End and Home take it to the right and left
/// edges, leaving y where it is.
#[trial]
fn page_keys_move_the_point_a_tenth_up_and_down_and_home_and_end_reach_the_side_edges() {
    let mut fixture = focused(point);
    let at = |fixture: &Fixture| *fixture.data().value("point", [Mixed::Mixed; 2]);
    let start = at(&fixture);
    key(&mut fixture, Key::PageUp, Modifiers::NONE);
    assert_eq!(at(&fixture), [start[0], Mixed::Same(40.0)], "y grows downwards, so up is a tenth of 100 less");
    key(&mut fixture, Key::PageDown, Modifiers::NONE);
    assert_eq!(at(&fixture), start);
    key(&mut fixture, Key::End, Modifiers::NONE);
    assert_eq!(at(&fixture), [Mixed::Same(100.0), start[1]]);
    key(&mut fixture, Key::Home, Modifiers::NONE);
    assert_eq!(at(&fixture), [Mixed::Same(0.0), start[1]]);
}

fn relative_dial(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let output = AngleDial::new(data.bind("angle", 0.0)).label("Angle").range(-100.0..=100.0).drag(DialDrag::Relative).show(ui);
    if *data.value("twice", false) && ui.ctx().current_pass_index() == 0 {
        ui.ctx().request_discard("the trial runs the frame twice");
    }
    output.into()
}

/// Assistive actions on a mixer dial still adjust its value when the arrow keys walk the strip.
#[trial]
fn a_spatial_dial_leaves_arrows_to_navigation_and_honours_accessible_steps() {
    use craft_behavior::{NavShape, Roving};
    use craft_ui::layout_components::Row;
    use craft_ui::testing::focus::AccessActionKind;
    let mut fixture = focused(|ui, data| {
        let mut shown = None;
        Row::new().roving(Roving::new(NavShape::Spatial)).show(ui, |ui, _| {
            shown = Some(AngleDial::new(data.bind("angle", 0.0)).label("Angle").range(0.0..=100.0).drag(DialDrag::Relative).show(ui));
        });
        shown.map(Into::into).unwrap_or_default()
    });
    let initial = angle(&fixture);
    key(&mut fixture, Key::ArrowUp, Modifiers::NONE);
    assert_eq!(angle(&fixture), initial);
    let dial = fixture.by_label("Angle").expect("the dial");
    fixture.access(AccessActionKind::Increment, &dial).settle();
    assert!(angle(&fixture) > initial);
    fixture.access(AccessActionKind::Decrement, &dial).settle();
    assert_eq!(angle(&fixture), initial);
}

/// A reverse sweep starts at its clockwise end. Dragging down leaves that end, while the numeric
/// direction of arrow steps and accessibility actions stays the same as on an ordinary slider.
#[trial]
fn a_reversed_sweep_inverts_drag_travel_but_keeps_the_numeric_scale() {
    let mut fixture = focused(|ui, data| {
        AngleDial::new(data.bind("angle", 0.0))
            .label("Angle")
            .range(0.0..=100.0)
            .drag(DialDrag::Relative)
            .sweep(135.0)
            .reverse_sweep(true)
            .show(ui)
            .into()
    });
    let at = fixture.by_label("Angle").expect("the dial").rect.center();
    let start = angle(&fixture);
    fixture.drag_at(at, Vec2::new(0.0, 12.0));
    let dragged = angle(&fixture);
    assert!(dragged > start);
    key(&mut fixture, Key::ArrowUp, Modifiers::NONE);
    assert!(angle(&fixture) > dragged);
}

fn relative_dial_text(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    AngleDial::new(data.bind("angle", 0.0)).label("Angle").range(-100.0..=100.0).drag(DialDrag::Relative).value_text("Center").show(ui).into()
}

#[trial]
fn a_relative_dial_ignores_the_press_and_follows_the_drag() {
    let mut fixture = shown(relative_dial);
    let at = fixture.by_label("Angle").expect("the dial").rect.center();
    edits(&mut fixture);
    fixture.drag_hold_at(at, Vec2::ZERO);
    assert!(edits(&mut fixture).is_empty());
    assert_eq!(angle(&fixture), 0.0);
    fixture.release_at(at);
    fixture.idle(30);
    *fixture.data().value("twice", false) = true;
    fixture.drag_hold_at(at, Vec2::new(20.0, -10.0));
    assert!(fixture.passes() > 1);
    let held = edits(&mut fixture);
    assert_eq!(held.iter().filter(|kind| **kind == EditKind::Begin).count(), 1);
    assert!(held.contains(&EditKind::Update));
    assert!(angle(&fixture) > 0.0);
    let next = at + Vec2::new(24.0, -10.0);
    fixture.frame(vec![craft_ui::testing::pointer::moved(next)]);
    assert!(fixture.passes() > 1);
    assert_eq!(edits(&mut fixture).iter().filter(|kind| **kind == EditKind::Update).count(), 1);
    fixture.release_at(next);
    assert!(edits(&mut fixture).contains(&EditKind::Commit));
    *fixture.data().value("twice", false) = false;

    let before = angle(&fixture);
    fixture.idle(30);
    fixture.drag_hold_at(at, Vec2::new(-15.0, 10.0));
    assert!(angle(&fixture) < before);
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.release_at(at + Vec2::new(-15.0, 10.0));
    assert_eq!(angle(&fixture), before);

    let travel = |mods: Modifiers| {
        let mut trial = shown(relative_dial);
        let at = trial.by_label("Angle").expect("the dial").rect.center();
        trial.hold(mods).drag_at(at, Vec2::new(8.0, 0.0));
        angle(&trial)
    };
    let ordinary = travel(Modifiers::NONE);
    assert!(travel(Modifiers::SHIFT) > ordinary);
    assert!(travel(Modifiers::ALT) < ordinary);

    let labelled = shown(relative_dial_text);
    let node = labelled.by_label("Angle").expect("the dial").node;
    assert_eq!(labelled.tree().value_of(node), Some("Center"));
    let degrees = shown(relative_dial);
    let node = degrees.by_label("Angle").expect("the dial").node;
    assert!(degrees.tree().value_of(node).is_some_and(|value| value.contains('°')));
}

#[trial]
fn vertical_dial_travel_ignores_sideways_movement_even_on_a_diagonal() {
    for modifiers in [DialDragModifiers::Standard, DialDragModifiers::ShiftFine] {
        let turn = |dx, dy| {
            let mut fixture = shown(relative_dial);
            // The starting value is between steps. A sideways drag must leave it there.
            *fixture.data().value("angle", 0.0) = 0.25_f64;
            fixture.root_value(DialDragAxes::Vertical).root_value(modifiers).settle();
            let start = angle(&fixture);
            let at = fixture.by_label("Angle").expect("the dial").rect.center();
            fixture.drag_at(at, Vec2::new(dx, dy));
            angle(&fixture) - start
        };
        let down = turn(0.0, 28.0);
        assert!(down < 0.0);
        assert_eq!(turn(28.0, 28.0), down);
        assert_eq!(turn(-28.0, 28.0), down);
        assert_eq!(turn(28.0, 0.0), 0.0);
    }
}

#[trial]
fn a_clamped_vertical_turn_backs_off_each_limit_without_retracing_the_overshoot() {
    for reverse in [false, true] {
        let mut fixture = shown(|ui, data| {
            let reversed = *data.value("reverse", false);
            AngleDial::new(data.bind("angle", 0.0))
                .label("Angle")
                .range(-100.0..=100.0)
                .drag(DialDrag::Relative)
                .sweep(135.0)
                .reverse_sweep(reversed)
                .show(ui)
                .into()
        });
        *fixture.data().value("reverse", false) = reverse;
        fixture.root_value(DialTravel::Fixed(140)).root_value(DialDragAxes::VerticalClamped).root_value(DialDragModifiers::ShiftFine).settle();
        let at = fixture.by_label("Angle").expect("the dial").rect.center();
        let up = Vec2::new(0.0, -100.0);
        fixture.drag_hold_at(at, up);
        let limit = angle(&fixture);
        assert!(if reverse { limit < 0.0 } else { limit > 0.0 });
        let end = at + up * 0.86;
        fixture.hold(Modifiers::SHIFT).frame(vec![craft_ui::testing::pointer::moved(end)]);
        let backed_off = angle(&fixture);
        assert!(backed_off.abs() < limit.abs());
        fixture.hold(Modifiers::NONE).release_at(end);
        assert_eq!(angle(&fixture), backed_off);
    }
}

#[trial]
fn shift_fine_scales_only_the_relative_dial_travel_made_while_shift_is_down() {
    let mut fixture = shown(relative_dial);
    fixture.root_value(DialTravel::Fixed(140)).root_value(DialDragModifiers::ShiftFine).settle();
    let at = fixture.by_label("Angle").expect("the dial").rect.center();
    let motion = Vec2::new(0.0, -14.0);
    fixture.drag_hold_at(at, motion);
    let ordinary = angle(&fixture);
    assert!(ordinary > 0.0);
    let end = at + motion * 2.0;
    fixture.hold(Modifiers::SHIFT).frame(vec![craft_ui::testing::pointer::moved(end)]);
    let reached = angle(&fixture);
    assert_eq!((reached - ordinary) * 10.0, ordinary, "the same motion with Shift adds a tenth as much");
    fixture.hold(Modifiers::NONE).release_at(end);
    assert_eq!(angle(&fixture), reached, "releasing Shift must not undo fine positioning");
}

/// A relative dial whose host counts the plain clicks it reports, as a send that connects on a click does.
fn counted_dial(ui: &mut Ui, data: &mut StoryData) -> EditResponse<f64> {
    let level = *data.value("level", 0.0_f64);
    let out = AngleDial::new(Bind::given(level)).label("Send").range(0.0..=1.0).step(0.01).drag(DialDrag::Relative).show(ui);
    if out.events.is_empty() && craft_ui::contract::clicked(&out.response) {
        *data.value("clicks", 0_u32) += 1;
    }
    if let Some(value) = out.value() {
        *data.value("level", 0.0_f64) = *value;
    }
    out
}

fn counted_dial_alone(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    counted_dial(ui, data).into()
}

/// The dial as a member of an arena, as every component in a docked panel is: the dock's area is an arena.
fn counted_dial_in_arena(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut shown = None;
    Slab::new(ContainerProps::new().arena(true)).id_salt("dock").show(ui, |ui, _| shown = Some(counted_dial(ui, data)));
    shown.map(Into::into).unwrap_or_default()
}

/// A plain click on a relative dial's face changes nothing and reports a click, so a host can act on it (a send that
/// connects on a click), whether the dial is a root or an arena's member; a drag on the face moves the value and
/// reports none.
#[trial]
fn a_plain_click_on_a_relative_dial_reports_a_click_and_a_drag_does_not() {
    for (place, show) in [("alone", counted_dial_alone as fn(&mut Ui, &mut StoryData) -> StoryOutput), ("in an arena", counted_dial_in_arena)] {
        let mut fixture = shown(show);
        let at = fixture.by_label("Send").expect("the dial").rect.center();
        fixture.click_at(at);
        fixture.idle(2);
        assert_eq!(*fixture.data().value("clicks", 0_u32), 1, "{place}: the click is reported once");
        assert_eq!(*fixture.data().value("level", 0.0_f64), 0.0, "{place}: and changes nothing");
        fixture.idle(30);
        fixture.drag_at(at, Vec2::new(0.0, -30.0));
        fixture.idle(2);
        assert!(*fixture.data().value("level", 0.0_f64) > 0.0, "{place}: the drag turns the dial");
        assert_eq!(*fixture.data().value("clicks", 0_u32), 1, "{place}: and is no click");
    }
}

fn relative_point(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let output = PointPicker::new(data.bind("point", Mixed::each([0.0, 0.0])), -100.0..=100.0, -100.0..=100.0)
        .y_up()
        .label("Point")
        .drag(PointDrag::Relative)
        .show(ui);
    if *data.value("twice", false) && ui.ctx().current_pass_index() == 0 {
        ui.ctx().request_discard("the trial runs the frame twice");
    }
    output.into()
}

#[trial]
fn a_relative_picker_moves_by_the_drag_and_not_to_the_press() {
    let mut fixture = shown(relative_point);
    let well = fixture.by_label("Point").expect("the picker").rect;
    let at = well.min + well.size() * 0.25;
    let start = *fixture.data().value("point", [Mixed::<f64>::Mixed; 2]);
    edits(&mut fixture);
    fixture.drag_hold_at(at, Vec2::ZERO);
    assert!(edits(&mut fixture).is_empty());
    assert_eq!(*fixture.data().value("point", [Mixed::Mixed; 2]), start);
    fixture.release_at(at);
    fixture.idle(30);
    *fixture.data().value("twice", false) = true;
    fixture.drag_hold_at(at, Vec2::new(20.0, -10.0));
    assert!(fixture.passes() > 1);
    let moved = *fixture.data().value("point", [Mixed::Mixed; 2]);
    assert!(moved[0].same() > start[0].same() && moved[1].same() > start[1].same());
    let held = edits(&mut fixture);
    assert_eq!(held.iter().filter(|kind| **kind == EditKind::Begin).count(), 1);
    assert!(held.contains(&EditKind::Update));
    let next = at + Vec2::new(24.0, -10.0);
    fixture.frame(vec![craft_ui::testing::pointer::moved(next)]);
    assert!(fixture.passes() > 1);
    assert_eq!(edits(&mut fixture).iter().filter(|kind| **kind == EditKind::Update).count(), 1);
    fixture.release_at(next);
    assert!(edits(&mut fixture).contains(&EditKind::Commit));
}

/// A relative dial under `DialTravel::Fixed` turns by a drag's share of those points: half of them is half the range.
/// Guards the root value reaching the drag: a dial that keeps the track's length turns by another amount.
#[trial]
fn a_dial_turns_by_its_share_of_the_apps_travel() {
    fn dial<const POINTS: u16>(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
        craft_ui::runtime::env::with_env(
            ui,
            |overrides| {
                overrides.values.set(craft_ui::value_drag::DialTravel::Fixed(POINTS));
            },
            |ui| relative_dial(ui, data),
        )
    }
    let turned = |dial: fn(&mut Ui, &mut StoryData) -> StoryOutput| {
        let mut fixture = shown(dial);
        let at = fixture.by_label("Angle").expect("the dial").rect.center();
        fixture.drag_at(at, Vec2::new(0.0, -50.0));
        angle(&fixture)
    };
    let (short, long) = (turned(dial::<200>), turned(dial::<400>));
    assert!((short - 50.0).abs() <= 1.0, "a quarter of the travel is a quarter of the 200 wide range: {short}");
    assert!((long * 2.0 - short).abs() <= 2.0, "twice the travel turns half as far: {long}, {short}");
}

/// Under `DialSize::Small` a dial is a header action's square (`size.icon.md` with `space.pad.control` round it),
/// smaller than the standard dial, as FilmCraft's Clip Mixer drew its pan knobs.
#[trial]
fn a_small_dial_is_a_header_actions_square() {
    let side = std::rc::Rc::new(std::cell::Cell::new(0.0_f32));
    let seen = side.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tokens = &craft_ui::runtime::env::Env::of(ui).tokens;
        seen.set(tokens.size.icon.md + 2.0 * tokens.space.pad.control);
        craft_ui::runtime::env::with_env(
            ui,
            |overrides| {
                overrides.values.set(craft_ui::value_drag::DialSize::Panel);
            },
            |ui| {
                let _ = AngleDial::new(craft_ui::contract::Bind::given(0.0)).label("Panel").id_salt("panel").show(ui);
            },
        );
        let _ = AngleDial::new(craft_ui::contract::Bind::given(0.0)).label("Standard").id_salt("standard").show(ui);
        craft_ui::runtime::env::with_env(
            ui,
            |overrides| {
                overrides.values.set(craft_ui::value_drag::DialSize::Small);
            },
            |ui| {
                let _ = AngleDial::new(craft_ui::contract::Bind::given(0.0)).label("Small").id_salt("small").show(ui);
            },
        );
    });
    fixture.room(Vec2::new(300.0, 300.0)).settle();
    let standard = fixture.by_label("Standard").expect("the standard dial").rect;
    let small = fixture.by_label("Small").expect("the small dial").rect;
    let side = side.get();
    assert!((small.width() - side).abs() < 0.5 && (small.height() - side).abs() < 0.5, "a small dial is {side} square: {small:?}");
    assert!(small.width() < standard.width(), "smaller than the standard dial: {small:?} {standard:?}");
    let panel = fixture.by_label("Panel").expect("the parameter dial").rect;
    assert!(small.width() < panel.width() && panel.width() < standard.width());
}

/// The well of a picker shown in a field's row beside two number fields, in a window `width` wide, under the app's
/// `PointPickerLeast` when `least` names one, and the plot's size.
fn well_beside_fields(width: f32, least: Option<PointPickerLeast>) -> (egui::Rect, Vec2) {
    use craft_ui::contract::{Bind, ShowContainer as _};
    use craft_ui::layout_components::{Row, Stack};
    use craft_ui::text::NumberField;
    let plot = std::rc::Rc::new(std::cell::Cell::new(Vec2::ZERO));
    let seen = std::rc::Rc::clone(&plot);
    let mut fixture = Fixture::new(move |ui| {
        let tokens = &craft_ui::runtime::env::Env::of(ui).tokens;
        seen.set(Vec2::new(tokens.size.plot.width, tokens.size.plot.height));
        craft_ui::form::Field::new("Center").show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                let point = [Mixed::Same(50.0), Mixed::Same(50.0)];
                PointPicker::new(Bind::given(point), 0.0..=100.0, 0.0..=100.0).label("Point").show(ui);
                Stack::new().show(ui, |ui, _| {
                    NumberField::new("Horizontal", Bind::given(Some(50.0))).show(ui);
                    NumberField::new("Vertical", Bind::given(Some(50.0))).show(ui);
                });
            });
        });
    });
    if let Some(least) = least {
        fixture.root_value(least);
    }
    fixture.room(Vec2::new(width, 600.0)).settle();
    (fixture.by_label("Point").expect("the picker").rect, plot.get())
}

/// By default a picker beside fields in a field's row too short for both stays a plot wide and high, so a press at the
/// centre of its row lands on it, as before apps could let it narrow; under `PointPickerLeast::Grab` it takes the width the
/// fields leave, down to the square that grabs the point.
#[trial]
fn a_point_picker_beside_fields_stays_a_plot_unless_the_app_lets_it_narrow() {
    let (well, plot) = well_beside_fields(260.0, None);
    assert!(well.width() >= plot.x - 0.5 && well.height() >= plot.y - 0.5, "the well stays a plot {plot:?}: {well:?}");
    let (narrow, _) = well_beside_fields(260.0, Some(PointPickerLeast::Grab));
    assert!(narrow.width() < plot.x - 0.5, "under Grab the well narrows below a plot {plot:?}: {narrow:?}");
}

/// A well with an aspect that its row narrows below a plot is as tall as its image at the width it is left, also in a
/// row sized from its content: a well that kept the plot's height would show its image between two empty bands.
#[trial]
fn a_point_picker_narrowed_by_a_content_sized_row_is_as_tall_as_its_image() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::ShowContainer as _;
    use craft_ui::layout_components::Row;
    const ASPECT: f32 = 2.0;
    let well_in = |width: f32| {
        let mut fixture = Fixture::new(|ui| {
            Row::new().show(ui, |ui, _| {
                let mut point = [Mixed::Same(0.5), Mixed::Same(0.5)];
                PointPicker::new(Bind::bound(&mut point), 0.0..=1.0, 0.0..=1.0).aspect(ASPECT).label("Point").show(ui);
                Button::new("Reset the point").show(ui);
            });
        });
        fixture.root_value(PointPickerLeast::Grab).room(Vec2::new(width, 600.0)).settle();
        fixture.by_label("Point").expect("the picker").rect
    };
    let (wide, narrow) = (well_in(800.0), well_in(280.0));
    assert!(narrow.width() < wide.width() - 0.5, "the row narrows the well: {narrow:?} against {wide:?}");
    assert!((narrow.height() - narrow.width() / ASPECT).abs() <= 1.0, "the well is as tall as its image: {narrow:?}");
}

#[trial]
fn a_dial_points_to_the_nearest_equivalent_angle_in_multi_turn_ranges() {
    use std::cell::Cell;
    use std::rc::Rc;
    for (range, start, expected) in [
        (-1080.0..=0.0, -900.0, -900.0),
        (-1080.0..=0.0, -899.0, -900.0),
        (0.0..=1080.0, 900.0, 900.0),
        (-1080.0..=0.0, -720.0, -900.0),
        (-180.0..=180.0, 0.0, -180.0),
        (-180.0..=180.0, 179.0, 180.0),
        (-180.0..=180.0, -179.0, -180.0),
    ] {
        let value = Rc::new(Cell::new(start));
        let shown = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut angle = shown.get();
            let _ = AngleDial::new(Bind::bound(&mut angle)).range(range.clone()).label("Angle").show(ui);
            shown.set(angle);
        });
        fixture.settle();
        let rect = fixture.by_label("Angle").expect("the angle dial").rect;
        let left = rect.center() - Vec2::new(rect.width() * 0.3, 0.0);
        fixture.drag_hold_at(left, Vec2::ZERO);
        fixture.release_at(left);
        fixture.settle();
        assert_eq!(value.get(), expected, "the left direction from {start} keeps the nearest turn");
    }
}
