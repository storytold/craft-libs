//! A host-selected context-menu reach is in device pixels, not document units.

use craft_behavior::geometry::quad::BoxState;
use craft_behavior::kurbo::{Affine, Point, Rect};
use craft_behavior::{CanvasTransform, CanvasView};
use craft_draw::ui::transform::{ApplyBy, TransformOverlay, TransformReach, TransformSession, TransformSettings, TransformTool};
use craft_ui::canvas::{Canvas, ToolHost, canvas_space, tool_pass};
use craft_ui::contract::Entry;
use craft_ui::contract::ShowContainer as _;
use craft_ui::contract::overlay::Opener;
use craft_ui::menu::Menu;
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::accesskit::{Action, ActionRequest, TreeId};
use egui::{Key, Modifiers, Pos2, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const FRAME: Rect = Rect::new(400.0, 300.0, 600.0, 450.0);

struct Seen {
    view: CanvasView,
    quad: [Point; 4],
    pixels_per_point: f32,
    far: Vec<Point>,
    other_apply: usize,
    host_context: bool,
}

struct Harness {
    fixture: Fixture,
    seen: Rc<RefCell<Seen>>,
}

fn harness(zoom: f64, density: f32, angle: f64, reach: Option<f32>, shown_only: bool) -> Harness {
    let center = FRAME.center();
    let rotation = Affine::translate(center.to_vec2()) * Affine::rotate(angle.to_radians()) * Affine::translate(-center.to_vec2());
    let original = BoxState::from_rect(FRAME);
    let session = TransformSession::<()>::with_state(FRAME, BoxState::new(original.quad.map(|p| rotation * p), center));
    let settings = TransformSettings::default();
    let seen = Rc::new(RefCell::new(Seen {
        view: CanvasView::new(egui::Rect::NOTHING, center, 1.0),
        quad: session.quad(),
        pixels_per_point: density,
        far: Vec::new(),
        other_apply: 0,
        host_context: false,
    }));
    let output = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, center, CanvasView::points_per_unit(zoom, density));
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            let env = Env::of(ui);
            // Canvas deliberately publishes no space during its measuring run.
            let Some(space) = canvas_space(&env.view()) else { return };
            let mut overlay = TransformOverlay::new("Free Transform", &session, &settings).id(egui::Id::unique("Transform under test"));
            if let Some(pixels) = reach {
                overlay = overlay.context_menu_reach(pixels);
            }
            if shown_only {
                overlay = overlay.reach(TransformReach::Shown);
            }
            let shown = overlay.show_at(ui, body.rect);
            let mut seen = output.borrow_mut();
            seen.view = space.view;
            seen.pixels_per_point = space.pixels_per_point;
            match shown.apply {
                Some(ApplyBy::SecondaryClickOutside { at, .. }) => seen.far.push(at),
                Some(_) => seen.other_apply += 1,
                None => {}
            }
            if let Some(pass) = tool_pass(&env.view()) {
                let mut tool = TransformTool::new(&session, shown.snapped);
                seen.host_context |= ToolHost::new().run(ui, &pass, &mut tool).context.is_some();
            }
        });
    });
    fixture.window(Vec2::new(1800.0, 1000.0)).pixels_per_point(density).settle();
    Harness { fixture, seen }
}

impl Harness {
    fn right_of_box(&self, pixels: f32) -> Pos2 {
        let seen = self.seen.borrow();
        let right = seen.quad.iter().map(|p| seen.view.to_screen(*p)).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        Pos2::new(right.x + pixels / seen.pixels_per_point, right.y)
    }

    fn secondary_then_move(&mut self, release: Pos2, later: Pos2) {
        assert!(self.fixture.shown().contains(release) && self.fixture.shown().contains(later));
        self.fixture.frame(vec![pointer::moved(release)]);
        self.fixture.frame(vec![pointer::secondary(release, true)]);
        self.fixture.frame(vec![pointer::secondary(release, false), pointer::moved(later)]);
        self.fixture.settle();
    }

    fn secondary(&mut self, at: Pos2) {
        assert!(self.fixture.shown().contains(at), "the test click must be in the actual window: {at:?}");
        self.fixture.frame(vec![pointer::moved(at)]);
        self.fixture.frame(vec![pointer::secondary(at, true)]);
        self.fixture.frame(vec![pointer::secondary(at, false)]);
        self.fixture.settle();
    }
}

#[trial]
fn near_secondary_clicks_keep_the_menu_at_each_zoom_and_device_density() {
    for zoom in [0.5, 1.09] {
        for density in [1.0, 2.0] {
            for angle in [0.0, 90.0] {
                for distance in [180.0, 200.0] {
                    let mut h = harness(zoom, density, angle, Some(200.0), false);
                    let at = h.right_of_box(distance);
                    h.secondary(at);
                    assert!(h.fixture.by_label("Distort").is_some(), "zoom={zoom}, density={density}, angle={angle}, distance={distance}");
                    assert!(h.seen.borrow().far.is_empty());
                    assert!(!h.seen.borrow().host_context, "the host must not open a second menu");
                }
            }
        }
    }
}

#[trial]
fn distant_secondary_clicks_apply_once_without_a_menu_or_host_fallthrough() {
    for zoom in [0.5, 1.09] {
        for density in [1.0, 2.0] {
            for angle in [0.0, 90.0, 45.0] {
                let mut h = harness(zoom, density, angle, Some(200.0), false);
                let at = h.right_of_box(225.0);
                let expected = h.seen.borrow().view.to_doc(at);
                h.secondary(at);
                h.fixture.settle();
                assert!(h.fixture.by_label("Distort").is_none());
                let seen = h.seen.borrow();
                assert_eq!(seen.far.len(), 1, "one apply, even after settled/rerun passes");
                assert!((seen.far[0] - expected).hypot() < 1e-6);
                assert_eq!(seen.other_apply, 0);
                assert!(!seen.host_context, "a distant secondary click still belongs to the box");
            }
        }
    }
}

/// The event stream keeps its release position even when a later move crosses the menu reach.
#[trial]
fn a_secondary_release_keeps_its_reach_when_a_later_move_crosses_the_boundary() {
    for (release_distance, later_distance, applies) in [(225.0, 180.0, true), (180.0, 225.0, false)] {
        let mut h = harness(1.09, 2.0, 45.0, Some(200.0), false);
        let release = h.right_of_box(release_distance);
        let later = h.right_of_box(later_distance);
        let expected = h.seen.borrow().view.to_doc(release);
        h.secondary_then_move(release, later);
        h.fixture.settle();
        assert_eq!(h.fixture.by_label("Distort").is_none(), applies, "the release decides the menu reach, not a later move");
        let seen = h.seen.borrow();
        if applies {
            assert_eq!(seen.far.len(), 1, "a distant release applies once across settled passes");
            assert!((seen.far[0] - expected).hypot() < 1e-6, "ApplyBy keeps the actual release's document position");
        } else {
            assert!(seen.far.is_empty(), "a nearby release keeps its menu despite later motion away");
        }
        assert_eq!(seen.other_apply, 0);
        assert!(!seen.host_context, "the release still belongs to the transform overlay");
    }
}

#[trial]
fn the_default_host_and_inside_clicks_keep_their_context_menu() {
    for reach in [None, Some(f32::NAN), Some(f32::INFINITY), Some(-1.0)] {
        let mut h = harness(1.0, 1.0, 90.0, reach, false);
        let at = h.right_of_box(567.0);
        h.secondary(at);
        assert!(h.fixture.by_label("Distort").is_some());
        assert!(h.seen.borrow().far.is_empty());
    }
    let mut h = harness(1.0, 1.0, 0.0, Some(0.0), false);
    let at = h.seen.borrow().view.to_screen(FRAME.center());
    h.secondary(at);
    assert!(h.fixture.by_label("Distort").is_some());
    assert!(h.seen.borrow().far.is_empty());
}

#[trial]
fn the_pointer_reach_does_not_change_keyboard_context_or_shown_only_reach() {
    let mut keyboard_menus = Vec::new();
    for reach in [None, Some(200.0)] {
        let mut h = harness(1.0, 1.0, 0.0, reach, false);
        // A click on the movable interior does not focus a stop. Tab focuses an actual box handle.
        h.fixture.key(Key::Tab, Modifiers::NONE).settle();
        assert!(h.fixture.focused().is_some(), "a real keyboard focus stop is required");
        let far = h.right_of_box(480.0);
        h.fixture.frame(vec![pointer::moved(far)]);
        h.fixture.key(Key::F10, Modifiers::SHIFT).settle();
        keyboard_menus.push(h.fixture.by_label("Distort").is_some());
        assert!(h.seen.borrow().far.is_empty());
    }
    assert_eq!(keyboard_menus[0], keyboard_menus[1], "the pointer policy preserves the handle's existing Shift-F10 routing");
    // A real routed ContextMenu request targets the opener rather than its focused handle.
    for reach in [None, Some(200.0)] {
        let mut h = harness(1.0, 1.0, 0.0, reach, false);
        let far = h.right_of_box(480.0);
        h.fixture.frame(vec![pointer::moved(far)]);
        h.fixture
            .frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::ShowContextMenu,
                target_tree: TreeId::ROOT,
                target_node: egui::Id::unique("Transform under test").accesskit_id(),
                data: None,
            })])
            .settle();
        assert!(h.fixture.by_label("Distort").is_some(), "the opener's routed context request is independent of pointer distance");
        assert!(h.seen.borrow().far.is_empty());
    }

    let mut shown = harness(1.0, 1.0, 0.0, Some(200.0), true);
    let at = shown.right_of_box(309.0);
    shown.secondary(at);
    assert!(shown.seen.borrow().far.is_empty());
    assert!(shown.fixture.by_label("Distort").is_none());
}

/// A transformed body's top layer is a descendant of the opener, not equal to it. Both the
/// public release query and the existing context trigger must accept that same routed release.
#[trial]
fn a_context_release_on_a_transformed_descendant_uses_the_same_opener_rule() {
    let releases = Rc::new(Cell::new(0));
    let descendant = Rc::new(Cell::new(false));
    let rect = Rc::new(Cell::new(egui::Rect::NOTHING));
    let (seen_releases, seen_descendant, seen_rect) = (Rc::clone(&releases), Rc::clone(&descendant), Rc::clone(&rect));
    let mut fixture = Fixture::new(move |ui| {
        let owner = Canvas::new("Context owner").transform(CanvasTransform::new(1.0, Vec2::ZERO)).show(ui, |ui, _| {
            Canvas::new("Transformed content").show(ui, |_, _| {});
        });
        let response = &owner.output.response;
        seen_rect.set(response.rect);
        if let Some(at) = Opener::context_release_at(response) {
            seen_releases.set(seen_releases.get() + 1);
            seen_descendant.set(ui.ctx().layer_id_at(at).is_some_and(|layer| layer != response.layer_id));
        }
        let _ = Menu::context("Owner context", response).pick(ui, &[Entry::new((), "Descendant context")]);
    });
    fixture.window(Vec2::new(800.0, 600.0)).settle();
    let at = rect.get().center();
    assert!(fixture.shown().contains(at));
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]).settle();
    assert!(descendant.get(), "the release is on an actual transformed child layer");
    assert_eq!(releases.get(), 1, "the shared query reports the owned release once");
    assert!(fixture.by_label("Descendant context").is_some(), "the original opener accepts that same release");
}
