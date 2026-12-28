//! `ThresholdEditor`: the knob row under the histogram and the Threshold Level row under that, the plot with no line
//! at the level and its last bin inside its edge, and the editor under a disabled scope.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::EditEvent;
use craft_imaging::ui::adjust::{AdjustContext, ThresholdEditor};
use craft_imaging::ui::histogram::{ChannelColor, HistogramData};
use craft_ui::contract::{Bind, Props as _, Role, ShowContainer as _};
use craft_ui::layout_components::Stack;
use craft_ui::style::DataChannel;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::epaint::StrokeKind;
use egui::{Key, Mesh, Modifiers, Rect, Shape, pos2, vec2};

/// The level after a drag along the editor's slider, and how many edits the editor reported, inside a Stack that is
/// `enabled` or not.
fn drag_level(enabled: bool) -> (f64, usize) {
    let seen = Rc::new(RefCell::new((128.0, 0)));
    let shown = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut seen = shown.borrow_mut();
        let (level, edits) = &mut *seen;
        Stack::new().enabled(enabled).show(ui, |ui, _| {
            let out = ThresholdEditor::new("Threshold", Bind::bound(level)).show(ui);
            *edits += out.events.into_iter().count();
        });
    });
    fixture.settle();
    let slider = fixture.by_role(Role::SLIDER).first().cloned().expect("the Threshold Level slider");
    // A quarter of the slider's travel, which the plot above it spans.
    let travel = fixture.by_label("Histogram").expect("the histogram").rect.width();
    fixture.drag(&slider, vec2(travel / 4.0, 0.0));
    fixture.settle();
    *seen.borrow()
}

#[trial]
fn a_disabled_scope_takes_no_edit_from_the_slider() {
    let (level, edits) = drag_level(true);
    assert!(edits > 0 && level != 128.0, "an enabled editor takes the drag ({edits} edits, level {level})");
    assert_eq!(drag_level(false), (128.0, 0), "a disabled scope takes no edit");
}

/// A histogram whose only pixels are at `level`.
fn spike(level: usize) -> HistogramData {
    let mut bins = [0u32; 256];
    bins[level] = 1000;
    HistogramData::tone(&bins[..], ChannelColor::Channel(DataChannel::Luma))
}

/// The editor over the host's level, starting at `level`, with the image's `histogram`.
fn editor(level: f64, histogram: HistogramData) -> (Fixture, Rc<RefCell<f64>>) {
    let held = Rc::new(RefCell::new(level));
    let shown = held.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = ThresholdEditor::new("Threshold", Bind::bound(&mut *shown.borrow_mut())).histogram(&histogram).show(ui);
    });
    fixture.settle();
    (fixture, held)
}

fn knob(fixture: &Fixture) -> Target {
    fixture.by_role(Role::SLIDER).first().cloned().expect("the Threshold Level knob")
}

fn field(fixture: &Fixture) -> Target {
    fixture.by_role(Role::SPIN_BUTTON).first().cloned().expect("the Threshold Level field")
}

fn plot(fixture: &Fixture) -> Target {
    fixture.by_label("Histogram").expect("the histogram")
}

/// The mesh of the plot's bars: the one mesh of the frame that lies in the plot and has a bar per bin.
fn bars(fixture: &mut Fixture) -> Mesh {
    let plot = plot(fixture).rect.expand(1.0);
    let mut meshes = fixture.frame_shapes().into_iter().filter_map(|shape| match shape {
        Shape::Mesh(mesh) if mesh.vertices.len() >= 256 && plot.contains_rect(mesh.calc_bounds()) => Some((*mesh).clone()),
        _ => None,
    });
    meshes.next_back().expect("the plot's bars")
}

/// Where the bars are tallest: the left and right ends of the top of the one bar a [`spike`] draws.
fn peak(bars: &Mesh) -> (f32, f32) {
    let top = bars.vertices.iter().map(|v| v.pos.y).fold(f32::INFINITY, f32::min);
    let at_top = bars.vertices.iter().filter(|v| v.pos.y <= top + 0.01).map(|v| v.pos.x);
    at_top.fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), x| (low.min(x), high.max(x)))
}

#[trial]
fn the_knob_stands_under_its_level_in_the_histogram() {
    for (level, wide) in [1usize, 128, 255].into_iter().flat_map(|level| [(level, false), (level, true)]) {
        let (mut fixture, _) = editor(level as f64, spike(level));
        if wide {
            fixture.window(vec2(2048.0, 600.0)).settle();
            assert!(plot(&fixture).rect.width() > 1500.0);
        }
        let (knob, plot) = (knob(&fixture), plot(&fixture));
        // The bar of a bin peaks at the bin's middle; the last bin's top runs on to the plot's end.
        let (bar, _) = peak(&bars(&mut fixture));
        assert!((knob.center().x - bar).abs() <= 0.75, "the knob at {level} stands under the bar of bin {level}: {} and {bar}", knob.center().x);
        assert!((knob.rect.top() - plot.rect.bottom()).abs() <= 1.0, "the knob row touches the plot: {:?} under {:?}", knob.rect, plot.rect);
        assert!(plot.rect.x_range().contains(knob.center().x), "the knob stays within the plot's width: {:?} in {:?}", knob.rect, plot.rect);
    }
}

#[trial]
fn the_editor_reports_what_the_fields_text_did() {
    let seen = Rc::new(RefCell::new((128.0, false, None, false)));
    let shown = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut seen = shown.borrow_mut();
        let (level, rejected, left_by_tab, lost) = &mut *seen;
        let out = ThresholdEditor::new("Threshold", Bind::bound(level)).show(ui);
        *rejected |= out.rejected;
        *left_by_tab = left_by_tab.or(out.left_by_tab);
        *lost |= out.text_lost_focus;
    });
    fixture.settle();
    fixture.click(&field(&fixture)).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("bad").settle();
    assert_eq!((seen.borrow().1, seen.borrow().2, seen.borrow().3), (false, None, false), "nothing ended while the text is typed");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let (level, rejected, left_by_tab, lost) = *seen.borrow();
    assert!(rejected, "the editor reports the text its field refused");
    assert_eq!(left_by_tab, Some(true), "the editor reports the Tab that left its field");
    assert!(lost, "the editor reports that its field's text lost the focus");
    assert_eq!(level, 128.0, "the refused text changes no level");
}

#[trial]
fn a_drag_and_a_press_on_the_knob_row_set_the_level_and_the_field_follows() {
    let (mut fixture, level) = editor(128.0, spike(128));
    let shows = |fixture: &Fixture, level: f64| {
        let field = field(fixture);
        assert_eq!(fixture.tree().value_of(field.node), Some(format!("{level}").as_str()), "the field shows the level");
    };
    // One level is one slot of the plot's 256.
    let slot = plot(&fixture).rect.width() / 256.0;
    fixture.drag(&knob(&fixture), vec2(64.0 * slot, 0.0)).settle();
    let dragged = *level.borrow();
    assert!((dragged - 192.0).abs() <= 2.0, "64 slots to the right of 128: {dragged}");
    assert_eq!(dragged.fract(), 0.0, "the level is whole: {dragged}");
    shows(&fixture, dragged);

    // Past the ends the level stops at 1 and at 255.
    fixture.drag(&knob(&fixture), vec2(-2000.0, 0.0)).settle();
    assert_eq!(*level.borrow(), 1.0);
    let low = knob(&fixture);
    fixture.drag(&low, vec2(2000.0, 0.0)).settle();
    assert_eq!(*level.borrow(), 255.0);
    let high = knob(&fixture);
    shows(&fixture, 255.0);

    // A press on the row off the knob jumps it there.
    let quarter = pos2(low.center().x + (high.center().x - low.center().x) / 4.0, low.center().y);
    fixture.click_at(quarter).settle();
    let jumped = *level.borrow();
    assert!((jumped - 64.0).abs() <= 2.0, "a quarter of the way along: {jumped}");
    assert!((knob(&fixture).center().x - quarter.x).abs() <= slot, "the knob stands where the press was");
    shows(&fixture, jumped);

    // A press on the plot is no press on the knob row.
    fixture.click_at(plot(&fixture).rect.center()).settle();
    assert_eq!(*level.borrow(), jumped, "the histogram takes no press");
}

#[trial]
fn the_knob_is_a_tab_stop_named_as_its_field_and_the_arrows_step_it() {
    let (mut fixture, level) = editor(128.0, spike(128));
    let (knob, field) = (knob(&fixture), field(&fixture));
    let tree = fixture.tree();
    assert_eq!(tree.name_of(knob.node), Some("Threshold Level"));
    assert_eq!(tree.name_of(field.node), Some("Threshold Level"));
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    let stepped = *level.borrow();
    assert!(stepped > 128.0 && stepped.fract() == 0.0, "Right on the focused knob raises the level by whole steps: {stepped}");
    fixture.key(Key::ArrowLeft, Modifiers::NONE).key(Key::ArrowLeft, Modifiers::NONE).settle();
    assert!(*level.borrow() < stepped, "Left lowers it: {}", *level.borrow());
    fixture.key(Key::End, Modifiers::NONE).settle();
    assert_eq!(*level.borrow(), 255.0, "End is the last level");
    fixture.key(Key::Home, Modifiers::NONE).settle();
    assert_eq!(*level.borrow(), 1.0, "Home is the first level");
}

#[trial]
fn the_histogram_draws_no_line_at_the_level() {
    let (mut fixture, _) = editor(90.0, spike(200));
    let plot = plot(&fixture).rect;
    let lines: Vec<Rect> = fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.fill.a() > 0 => Some(rect.rect),
            _ => None,
        })
        .filter(|rect| plot.expand(1.0).contains_rect(*rect) && rect.width() < plot.width() / 8.0 && rect.height() > plot.height() / 2.0)
        .collect();
    assert!(lines.is_empty(), "no line stands across the plot: {lines:?}");
}

#[trial]
fn the_level_row_starts_at_the_start_edge_with_the_field_after_its_label() {
    let (fixture, _) = editor(128.0, spike(128));
    let (field, group) = (field(&fixture).rect, fixture.by_label("Threshold").expect("the editor").rect);
    let label = fixture.by_role(Role::LABEL).into_iter().find(|label| fixture.tree().name_of(label.node) == Some("Threshold Level"));
    let label = label.expect("the row's label").rect;
    let colon = fixture.texts().iter().find(|text| text.text.trim() == ":").expect("the label ends with a colon").rect;
    assert!((label.left() - group.left()).abs() <= 1.0, "the label starts the row: {label:?} in {group:?}");
    assert!(colon.left() >= label.left() && colon.right() <= field.left(), "the colon ends the label, before the field: {colon:?}");
    assert!(field.left() > label.center().x, "the field stands after the label: {field:?} after {label:?}");
    assert!(field.left() - colon.right() < label.width(), "the field follows the label at once: {field:?} after {colon:?}");
    assert!(group.right() - field.right() > field.left() - colon.right(), "the row is not pushed to the end edge: {field:?} in {group:?}");
    assert!(field.top() > plot(&fixture).rect.bottom(), "the row lies under the plot and the knob");
    assert!(field.top() >= knob(&fixture).rect.bottom(), "the row lies under the knob");
}

/// How wide the bars are halfway up the tallest one, in points: the sum of the spans of a scan line there that lie
/// in a triangle of the mesh.
fn width_at_half_height(bars: &Mesh) -> f32 {
    const STEP: f32 = 0.01;
    let bounds = bars.calc_bounds();
    let y = bounds.center().y;
    let inside = |x: f32| {
        bars.indices.as_chunks::<3>().0.iter().any(|t| {
            let [a, b, c] = [0, 1, 2].map(|i| bars.vertices[t[i] as usize].pos);
            let side = |p: egui::Pos2, q: egui::Pos2| (q.x - p.x) * (y - p.y) - (q.y - p.y) * (x - p.x);
            let sides = [side(a, b), side(b, c), side(c, a)];
            sides.iter().all(|s| *s >= 0.0) || sides.iter().all(|s| *s <= 0.0)
        })
    };
    let samples = (bounds.width() / STEP).ceil() as usize;
    (0..samples).filter(|i| inside(bounds.left() + (*i as f32 + 0.5) * STEP)).count() as f32 * STEP
}

#[trial]
fn the_last_bin_stands_inside_the_plots_edge_as_wide_as_any_bar() {
    // Inside the plot's edge: the one stroked rect over the plot, less its stroke.
    let inside_edge = |fixture: &mut Fixture| {
        let plot = plot(fixture).rect.expand(1.0);
        let found = fixture.frame_shapes().into_iter().find_map(|shape| match shape {
            Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke_kind == StrokeKind::Inside && plot.contains_rect(rect.rect) => {
                (rect.rect.width() > plot.width() / 2.0).then_some(rect.rect.shrink(rect.stroke.width))
            }
            _ => None,
        });
        found.expect("the plot's edge")
    };
    let (mut white, _) = editor(128.0, spike(255));
    let inside = inside_edge(&mut white);
    let last = bars(&mut white);
    let (left, right) = peak(&last);
    assert!(right > left, "the bar of 255 has a top: {left}..{right}");
    assert!(right <= inside.right() + 0.01, "the bar of 255 ends inside the edge: {right} in {inside:?}");
    let (mut black, _) = editor(128.0, spike(0));
    let inside = inside_edge(&mut black);
    let first = bars(&mut black);
    assert!(peak(&first).0 >= inside.left() - 0.01, "the bar of 0 starts inside the edge: {:?} in {inside:?}", peak(&first));
    // Every bar is as wide halfway up, the end ones too.
    let (mut grey, _) = editor(128.0, spike(100));
    let any = width_at_half_height(&bars(&mut grey));
    for (name, bar) in [("255", &last), ("0", &first)] {
        let end = width_at_half_height(bar);
        assert!((end - any).abs() <= 0.1, "the bar of {name} is as wide as the bar of 100: {end} and {any}");
    }
}

#[trial]
fn a_drag_of_the_knob_is_one_gesture_named_as_the_level() {
    let seen = Rc::new(RefCell::new((128.0, Vec::new())));
    let shown = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut seen = shown.borrow_mut();
        let (level, events) = &mut *seen;
        let out = ThresholdEditor::new("Threshold", Bind::bound(level)).show(ui);
        events.extend(out.events);
    });
    fixture.settle();
    let travel = plot(&fixture).rect.width();
    fixture.drag(&knob(&fixture), vec2(travel / 4.0, 0.0)).settle();
    let (level, events) = &*seen.borrow();
    let begins: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            EditEvent::Begin { label, .. } => Some(&**label),
            _ => None,
        })
        .collect();
    assert_eq!(begins, ["Threshold Level"], "one gesture, named as the field's edits are");
    let ends: Vec<f64> = events
        .iter()
        .filter_map(|event| match event {
            EditEvent::Commit { after, .. } => Some(*after),
            _ => None,
        })
        .collect();
    assert_eq!(ends, [*level], "the drag ends in one commit of the level the host holds");
}

/// The level after the wheel turns over the knob row, which has no focus, in a dialog or in the Properties panel.
fn wheeled_over_the_knob(context: AdjustContext) -> f64 {
    let held = Rc::new(RefCell::new(128.0));
    let shown = held.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = ThresholdEditor::new("Threshold", Bind::bound(&mut *shown.borrow_mut())).context(context).show(ui);
    });
    fixture.settle();
    let over = knob(&fixture).center();
    fixture.frame(vec![pointer::moved(over)]).frame(vec![pointer::wheel_lines(1.0)]).idle(8);
    *held.borrow()
}

#[trial]
fn the_wheel_over_the_unfocused_knob_steps_the_level_in_a_dialog_only() {
    let stepped = wheeled_over_the_knob(AdjustContext::dialog(true));
    assert!(stepped != 128.0 && stepped.fract() == 0.0, "a dialog's knob takes the wheel without focus, by whole levels: {stepped}");
    assert_eq!(wheeled_over_the_knob(AdjustContext::properties(true)), 128.0, "a Properties panel's knob waits for the focus");
}

/// A press on the knob row while the field holds typed text ends the field's edit first: the level is where the
/// press put the knob, and the typed level is what the knob's edit undoes to.
#[trial]
fn a_press_on_the_knob_row_that_ends_the_fields_typing_wins_over_the_typed_level() {
    let seen = Rc::new(RefCell::new((128.0, Vec::new())));
    let shown = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut seen = shown.borrow_mut();
        let (level, events) = &mut *seen;
        let out = ThresholdEditor::new("Threshold", Bind::bound(level)).show(ui);
        events.extend(out.events);
    });
    fixture.settle();
    let at = knob(&fixture).center();
    let quarter = pos2(at.x - plot(&fixture).rect.width() / 4.0, at.y);
    fixture.click(&field(&fixture)).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("200").settle();
    seen.borrow_mut().1.clear();
    fixture.click_at(quarter).settle();
    let (level, events) = &*seen.borrow();
    let from: Vec<Option<f64>> = events
        .iter()
        .filter_map(|event| match event {
            EditEvent::Set { before, .. } | EditEvent::Begin { before, .. } => Some(before.same().copied()),
            _ => None,
        })
        .collect();
    assert_eq!(from.last(), Some(&Some(200.0)), "the knob's edit starts at the typed level: {from:?}");
    assert!(*level < 128.0, "the press put the level left of where the knob stood, not at the typed 200: {level}");
    assert!((knob(&fixture).center().x - quarter.x).abs() <= 2.0, "the knob stands where the press was");
}
