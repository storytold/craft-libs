//! The grip under an inline graph, which changes its height.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{Mixed, PartKey, Selection};
use craft_timeline::ui::{GraphEditor, GraphLayout, GraphMode, GraphRange, GraphResize, GraphScale, KeyframeId, TimelineView};
use craft_timeline::{FrameRate, Tick, TimeFormat, TimeView};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, vec2};

/// The heights a graph with a grip under it shows: the one its host binds, and those of the graph, of its scale and of
/// a graph without a height.
#[derive(Default)]
struct Heights {
    bound: f32,
    graph: f32,
    scale: f32,
    standard: f32,
    /// The last height the grip reported as done, which a host saves.
    saved: f32,
}

/// The grip under a graph makes it, and the scale beside it, taller and shorter by a drag and by the arrow keys. Each
/// drag starts from the height the graph has, and the height stays between a short plot and six standard ones.
/// Assistive technology reads that height and sets it.
#[trial]
fn the_grip_under_a_graph_changes_its_height() {
    let seen = Rc::new(RefCell::new(Heights::default()));
    let shown = seen.clone();
    let mut view = TimeView::new(Tick::ZERO, 50.0);
    let mut fixture = Fixture::new(move |ui| {
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("a drag counts once however often a frame is laid out");
        }
        let selection = Selection::single(KeyframeId::new(1));
        let mut range = GraphRange::default();
        let mut seen = shown.borrow_mut();
        // Nothing stored yet: the standard height.
        if seen.bound == 0.0 {
            seen.bound = GraphResize::height(ui, GraphMode::Value, seen.bound);
        }
        TimelineView::new("Timeline", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_24), Tick::from_seconds_f64(10.0)).show(
            ui,
            |ui, _| {
                let standard = GraphEditor::new("Standard graph", Bind::given(GraphRange::default()), &[], &selection).layout(GraphLayout::Inline);
                seen.standard = standard.show(ui).range.response.rect.height();
                seen.scale = GraphScale::new("Value", GraphMode::Value, "1").plot_height(seen.bound).show(ui).rect.height();
                let graph = GraphEditor::new("Graph", Bind::bound(&mut range), &[], &selection).layout(GraphLayout::Inline);
                seen.graph = graph.plot_height(seen.bound).show(ui).range.response.rect.height();
                let done = GraphResize::new("Graph Height", Bind::bound(&mut seen.bound)).show(ui).events.committed().copied();
                seen.saved = done.unwrap_or(seen.saved);
            },
        );
    });
    fixture.room(vec2(600.0, 1400.0));
    fixture.settle();
    let height = || seen.borrow().bound;
    let drag = |fixture: &mut Fixture, by: f32| {
        let grip = fixture.by_label("Graph Height").expect("the grip");
        fixture.drag(&grip, vec2(0.0, by));
        fixture.settle();
    };
    let standard = seen.borrow().standard;
    assert!((height() - standard).abs() < 0.5, "nothing stored is the standard height");
    let grip = fixture.by_label("Graph Height").expect("the grip");
    let told = fixture.tree().numeric_of(grip.node).and_then(|numeric| numeric.value);
    assert_eq!(told, Some(f64::from(height())), "the grip's value is the height, not where it lies");
    for by in [60.0, 20.0] {
        let from = height();
        drag(&mut fixture, by);
        assert!((height() - from - by).abs() < 1.5, "taller by the drag: {from} to {}", height());
        let seen = seen.borrow();
        assert!((seen.graph - seen.bound).abs() < 0.5, "the graph is as tall as it says");
        assert!((seen.scale - seen.graph).abs() < 0.5, "and its scale as tall as the graph");
        assert_eq!(seen.saved, seen.bound, "the host hears the height to save");
    }
    let from = height();
    let grip = fixture.by_label("Graph Height").expect("the grip").center();
    fixture.drag_at_pausing(grip, vec2(0.0, 40.0), |fixture| {
        fixture.key(Key::Escape, Modifiers::NONE);
    });
    fixture.settle();
    assert!((height() - from).abs() < 0.5, "Escape puts the height back: {}", height());
    assert_eq!(seen.borrow().saved, from, "and there is nothing new to save");
    drag(&mut fixture, 30.0);
    assert!((height() - from - 30.0).abs() < 1.5, "the drag after it starts afresh: {}", height());
    let from = height();
    let grip = fixture.by_label("Graph Height").expect("the grip").center();
    fixture.drag_hold_at(grip, vec2(0.0, 40.0)).release_at(grip + vec2(0.0, 55.0));
    fixture.settle();
    assert!((height() - from - 55.0).abs() < 1.5, "the height where the button came up: {from} to {}", height());
    assert_eq!(seen.borrow().saved, height(), "which the host hears");
    for _ in 0..8 {
        fixture.key(Key::Tab, Modifiers::NONE);
        if fixture.focused_stop().and_then(|(_, part)| part).is_some_and(|part| part.key == PartKey::new("grip")) {
            break;
        }
    }
    let from = height();
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.settle();
    assert!(height() > from, "the down arrow makes it taller");
    assert_eq!(seen.borrow().saved, height(), "which the host hears too");
    fixture.key(Key::ArrowUp, Modifiers::NONE);
    fixture.settle();
    assert!((height() - from).abs() < 0.5, "and the up arrow shorter");
    let asked = standard * 1.5;
    let grip = fixture.by_label("Graph Height").expect("the grip");
    fixture.access(AccessActionKind::SetValue(f64::from(asked)), &grip).settle();
    assert_eq!(height(), asked, "a screen reader sets the height");
    assert_eq!(seen.borrow().saved, asked, "which the host hears too");
    let grip = fixture.by_label("Graph Height").expect("the grip");
    fixture.access(AccessActionKind::SetValue(1e9), &grip).settle();
    assert!(height() > asked && height() <= standard * 6.0 + 0.5, "a set height stays in range: {}", height());
    drag(&mut fixture, -800.0);
    assert!(height() > 0.0 && height() < standard, "no shorter than a short plot: {}", height());
    drag(&mut fixture, 1300.0);
    assert!(height() > standard * 2.0 && height() <= standard * 6.0 + 0.5, "no taller than six standard plots: {}", height());
}

/// A height that comes from elsewhere while the pointer holds the grip ends the drag: the button coming up does not
/// write the drag's height over it. A set value that asks for the height shown is no edit to save.
#[trial]
fn a_drag_the_grip_lost_writes_nothing_when_the_button_comes_up() {
    let shown = Rc::new(RefCell::new((0.0_f32, None::<f32>)));
    let bound = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        let (height, saved) = &mut *bound.borrow_mut();
        if *height == 0.0 {
            *height = GraphResize::height(ui, GraphMode::Value, *height);
        }
        let done = GraphResize::new("Graph Height", Bind::bound(height)).show(ui).events.committed().copied();
        *saved = done.or(*saved);
    });
    fixture.settle();
    let start = shown.borrow().0;
    let held = |fixture: &mut Fixture| {
        fixture.settle();
        *shown.borrow_mut() = (start, None);
        fixture.settle();
        let grip = fixture.by_label("Graph Height").expect("the grip").center();
        fixture.drag_hold_at(grip, vec2(0.0, 40.0));
        assert!(shown.borrow().0 > start, "the drag holds a taller graph");
        grip + vec2(0.0, 55.0)
    };
    let other = start * 2.0;
    // noticed in a frame of its own, and in the frame the button comes up in
    for frames in [2, 0] {
        let up = held(&mut fixture);
        shown.borrow_mut().0 = other;
        fixture.idle(frames).release_at(up).settle();
        assert_eq!(shown.borrow().0, other, "the host's height stays ({frames} frames before the release)");
    }
    let up = held(&mut fixture);
    let grip = fixture.by_label("Graph Height").expect("the grip");
    fixture.access(AccessActionKind::SetValue(f64::from(other)), &grip).idle(2).release_at(up).settle();
    assert_eq!(*shown.borrow(), (other, Some(other)), "a set height stays too");
    held(&mut fixture);
    let grip = fixture.by_label("Graph Height").expect("the grip");
    let asked = f64::from(shown.borrow().0);
    fixture.access(AccessActionKind::SetValue(asked), &grip).idle(2).key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(*shown.borrow(), (start, None), "Escape puts the height back, and nothing was to save");

    // the pointer moves on in the frame that asks for the height shown until then
    let up = held(&mut fixture);
    let grip = fixture.by_label("Graph Height").expect("the grip");
    let asked = shown.borrow().0;
    fixture.frame(vec![moved(up), access_request_on(AccessActionKind::SetValue(f64::from(asked)), &grip)]);
    fixture.idle(2).release_at(up).settle();
    assert_eq!(*shown.borrow(), (asked, Some(asked)), "the set height wins over the move beside it");
}

/// A host's stored height is kept inside the grip's range, and one that is none shows the mode's standard height.
#[trial]
fn a_stored_graph_height_is_kept_in_range() {
    let mut fixture = Fixture::new(|ui| {
        let height = |mode, stored| GraphResize::height(ui, mode, stored);
        let value = height(GraphMode::Value, 0.0);
        let speed = height(GraphMode::Speed, 0.0);
        assert!(speed < value, "a speed graph is the short one");
        for none in [-5.0, f32::NAN, f32::INFINITY] {
            assert_eq!(height(GraphMode::Value, none), value);
        }
        assert_eq!(height(GraphMode::Value, 1.0), speed, "no shorter than a short plot");
        assert!(height(GraphMode::Value, 1e9) < 1e9);
        let between = (speed + value) / 2.0;
        assert_eq!(height(GraphMode::Speed, between), between);
    });
    fixture.settle();
}

/// A grip for graphs of several heights shows none: it draws nothing and a drag on it changes nothing.
#[trial]
fn a_grip_with_a_mixed_height_draws_nothing() {
    let shown = Rc::new(RefCell::new(Mixed::Mixed));
    let bound = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        GraphResize::new("Graph Height", Bind::bound_mixed(&mut bound.borrow_mut())).show(ui);
    });
    fixture.settle();
    let middle = fixture.shown().center();
    fixture.drag_at(middle, vec2(0.0, 40.0)).settle();
    assert_eq!(*shown.borrow(), Mixed::<f32>::Mixed);
}
