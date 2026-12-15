//! The Rotate View options dial follows the view, exposes its actual angle and sets it from the pointer
//! (photocraft#18741, photocraft#19013).

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::canvas::{Canvas, NavigateBar, RotateViewTool, ToolHost, tool_pass};
use craft_ui::contract::{Bind, ShowContainer as _};
use craft_ui::runtime::access::Role;
use craft_ui::runtime::env::{Word, WordRows, WordsOverride, with_env};
use craft_ui::testing::{Fixture, Target, pointer, trial};
use craft_ui::value_drag::AngleOrientation;
use egui::{Modifiers, Shape, Vec2};
use std::cell::Cell;
use std::rc::Rc;

fn rig(translated: bool, canvas: bool) -> (Fixture, Rc<Cell<CanvasView>>) {
    let view = Rc::new(Cell::new(CanvasView::new(egui::Rect::ZERO, Point::new(600.0, 450.0), 0.5)));
    let shown = Rc::clone(&view);
    let mut tool = RotateViewTool::default();
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.words = translated
                    .then(|| WordsOverride::Overlay(WordRows::new().row(Word::keyed("navigateBar.rotationDial", "Rotation Angle"), "Drehwinkel")));
            },
            |ui| {
                let mut current = shown.get();
                Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
                    NavigateBar::rotate_view(Bind::bound(&mut current)).show(ui);
                });
                if canvas {
                    current.rect = ui.available_rect_before_wrap();
                    let mut reply = None;
                    let output = Canvas::new("Document").document(Size::new(1200.0, 900.0)).view(current).show(ui, |ui, body| {
                        if let Some(pass) = tool_pass(&body.env) {
                            reply = Some(ToolHost::new().run(ui, &pass, &mut tool));
                        }
                    });
                    current = reply.and_then(|reply| reply.view).or(output.output.view).unwrap_or(current);
                }
                shown.set(current);
            },
        );
    });
    fixture.window(Vec2::new(640.0, if canvas { 420.0 } else { 100.0 })).record_paint().settle();
    (fixture, view)
}

fn dial(fixture: &Fixture) -> Target {
    *fixture.by_role(Role::SLIDER).first().expect("the Rotate View options have an angle dial")
}

fn needle(fixture: &mut Fixture, dial: Target) -> Vec2 {
    let center = dial.center();
    fixture
        .frame_shapes()
        .into_iter()
        .find_map(|shape| {
            let (from, to) = match shape {
                Shape::LineSegment { points, .. } => (points[0], points[1]),
                Shape::Path(path) if path.points.len() == 2 => (path.points[0], path.points[1]),
                _ => return None,
            };
            (from.distance(center) < 0.01 && to.distance(center) > 1.0 && dial.rect.contains(to)).then_some(to - from)
        })
        .expect("the dial paints a needle from its center")
        .normalized()
}

#[trial]
fn each_dial_orientation_round_trips_its_angle() {
    for orientation in [AngleOrientation::CounterClockwise, AngleOrientation::Clockwise, AngleOrientation::ClockwiseFromDown] {
        for angle in [-180.0, -90.0, 0.0, 45.0, 90.0, 179.5, 180.0] {
            let read = orientation.angle_of(orientation.direction(angle));
            let difference = (read - angle + 180.0).rem_euclid(360.0) - 180.0;
            assert!(difference.abs() < 1e-4, "{orientation:?} {angle} -> {read}");
        }
    }
}

#[trial]
fn dial_orientations_use_the_positive_half_turn_endpoint() {
    for (orientation, half_turn) in
        [(AngleOrientation::ClockwiseFromDown, Vec2::UP), (AngleOrientation::CounterClockwise, Vec2::LEFT), (AngleOrientation::Clockwise, Vec2::DOWN)]
    {
        assert_eq!(orientation.angle_of(half_turn), 180.0, "the documented half-turn for {orientation:?}");
        assert_eq!(orientation.angle_of(-half_turn), 0.0, "the opposite direction remains zero");
    }
    let orientation = AngleOrientation::ClockwiseFromDown;
    assert_eq!(orientation.angle_of(Vec2::new(-0.0, -1.0)), 180.0, "the other zero sign selects the same endpoint");
    let left = orientation.angle_of(Vec2::new(-0.001, -1.0));
    let right = orientation.angle_of(Vec2::new(0.001, -1.0));
    assert!(left > 0.0 && left < 180.0 && right > -180.0 && right < 0.0, "nearby directions retain their sides: {left}, {right}");
}

#[trial]
fn the_rotation_dial_sits_beside_the_field_and_exposes_the_current_angle() {
    let (mut fixture, view) = rig(false, false);
    for (angle, direction) in [
        (0.0, Vec2::UP),
        (90.0, Vec2::RIGHT),
        (-90.0, Vec2::LEFT),
        (180.0, Vec2::DOWN),
        (270.0, Vec2::LEFT),
        (-270.0, Vec2::RIGHT),
        (720.0, Vec2::UP),
        (-720.0, Vec2::UP),
    ] {
        let current = view.get().rotation(angle);
        view.set(current);
        fixture.frame(Vec::new());
        let dial = dial(&fixture);
        let field = fixture.by_role(Role::SPIN_BUTTON)[0];
        assert!(dial.rect.left() >= field.rect.right(), "the dial is beside the angle field");
        assert_eq!(fixture.tree().name_of(dial.node), Some("Rotation Angle"));
        let numeric = fixture.tree().numeric_of(dial.node).expect("the dial exposes its angle");
        assert_eq!(numeric.value, Some(angle));
        assert!(numeric.range.contains(&angle), "the accessible range includes the raw view angle {angle}");
        assert_eq!(view.get().rotation, angle, "displaying the dial does not normalize the view");
        assert!((needle(&mut fixture, dial) - direction).length() < 1e-3, "the needle follows {angle} degrees");
    }
}

#[trial]
fn the_rotation_dial_has_a_translated_name() {
    let (fixture, _) = rig(true, false);
    assert_eq!(fixture.tree().name_of(dial(&fixture).node), Some("Drehwinkel"));
}

/// The view's angle after a click on the dial `offset` from its centre.
fn clicked(offset: Vec2, start: f64, modifiers: Modifiers) -> f64 {
    let (mut fixture, view) = rig(false, false);
    view.set(view.get().rotation(start));
    fixture.frame(Vec::new());
    let center = dial(&fixture).center();
    fixture.hold(modifiers).click_at(center + offset).hold(Modifiers::NONE).settle();
    view.get().rotation
}

#[trial]
fn a_click_sets_the_angle_to_the_pointers_direction_clockwise_from_up() {
    // Absolute, not added to the angle before: each click starts from 30 degrees.
    for (offset, angle) in [
        (Vec2::new(0.0, -12.0), 0.0),
        (Vec2::new(12.0, 0.0), 90.0),
        (Vec2::new(-12.0, 0.0), -90.0),
        (Vec2::new(0.0, 12.0), 180.0),
        // atan(10 / 3) = 73.30 degrees: whole degrees.
        (Vec2::new(10.0, -3.0), 73.0),
    ] {
        assert_eq!(clicked(offset, 30.0, Modifiers::NONE), angle, "a click at {offset:?}");
    }
}

#[trial]
fn shift_does_not_snap_on_the_dial() {
    // atan(8.66 / 5) = 60 degrees, which a 45-degree snap would turn into 45.
    assert_eq!(clicked(Vec2::new(8.66, -5.0), 0.0, Modifiers::SHIFT), 60.0);
}

#[trial]
fn a_drag_follows_the_pointer_outside_the_dial() {
    let (mut fixture, view) = rig(false, false);
    let dial = dial(&fixture);
    let from = dial.center() + Vec2::new(-10.0, 0.0);
    // 52 right and 30 down: 90 + atan(30 / 52) = 119.98 degrees, well outside the dial's face.
    let by = Vec2::new(62.0, 30.0);
    assert!(!dial.rect.contains(from + by), "the drag ends outside the dial");
    fixture.drag_hold_at(from, by);
    assert_eq!(view.get().rotation, 120.0, "the held drag follows the pointer");
    fixture.release_at(from + by).settle();
    assert_eq!(view.get().rotation, 120.0);
    // Across the bottom the angle runs on through 180 to the negative side.
    let (mut fixture, view) = rig(false, false);
    let center = dial.center();
    fixture.drag_hold_at(center + Vec2::new(5.0, 12.0), Vec2::new(-10.0, 0.0));
    let past = view.get().rotation;
    assert!(past < -150.0, "a drag past straight down reads {past}, on the negative side");
    fixture.release_at(center + Vec2::new(-5.0, 12.0));
}

#[trial]
fn the_rotation_dial_updates_while_a_canvas_rotation_drag_is_still_held() {
    let (mut fixture, view) = rig(false, true);
    let center = view.get().rect.center();
    let from = center + Vec2::new(100.0, 0.0);
    let to = center + Vec2::new(0.0, 100.0);
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame_held(vec![pointer::press(from)]);
    fixture.frame_held(vec![pointer::moved(to)]);
    fixture.idle(1);
    let angle = view.get().rotation;
    assert!((angle - 90.0).abs() < 1e-3, "the held canvas drag turns the view");
    let dial = dial(&fixture);
    assert_eq!(fixture.tree().numeric_of(dial.node).and_then(|numeric| numeric.value), Some(angle));
    assert!((needle(&mut fixture, dial) - Vec2::RIGHT).length() < 1e-3);
    fixture.release_at(to);
}

#[trial]
#[ignore]
fn render_rotation_dial_offscreen() {
    use craft_theme::{Contrast, Mode};
    use craft_ui::testing::snapshot::Renderer;
    let directory = std::env::var_os("CRAFT_DIAL_SNAPSHOT_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    std::fs::create_dir_all(&directory).expect("create the snapshot directory");
    let mut renderer = Renderer::new();
    for (mode, name) in [(Mode::Light, "light"), (Mode::Dark, "dark")] {
        let (mut fixture, view) = rig(false, false);
        fixture.theme(mode, Contrast::Standard).settle();
        for angle in [0.0, 90.0, -90.0, 180.0] {
            let mut current = view.get();
            current.rotation = angle;
            view.set(current);
            fixture.frame(Vec::new());
            let paint = fixture.take_paint().expect("the fixture recorded paint");
            let image = renderer.render(fixture.ctx(), paint).expect("render the options bar offscreen");
            image.save(directory.join(format!("rotation-dial-{name}-{angle}.png"))).expect("save the rendered options bar");
        }
        renderer.finish();
    }
}
