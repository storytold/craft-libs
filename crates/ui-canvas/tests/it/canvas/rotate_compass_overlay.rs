//! The Rotate View drag's compass stays at the view centre and points to the image's top (#18742).

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::canvas::{
    Canvas, Momentary, MomentaryCommands, NavigationOptions, NoTool, RotateViewTool, ToolHost, ViewCommands, ViewRequest, tool_pass,
};
use craft_ui::contract::ShowContainer as _;
use craft_ui::runtime::commands::FirePhase;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Event, Key, Modifiers, Pos2, Shape};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct Rig {
    fixture: Fixture,
    view: Rc<Cell<Option<CanvasView>>>,
    reset: Rc<Cell<bool>>,
}

impl Rig {
    fn new(rotation: f64, flip_x: bool, momentary: bool) -> Self {
        let view = Rc::new(Cell::new(None::<CanvasView>));
        let reset = Rc::new(Cell::new(false));
        let (shown_view, asked_reset) = (Rc::clone(&view), Rc::clone(&reset));
        let tool = Rc::new(RefCell::new(RotateViewTool::default()));
        let mut held = Momentary::new(NavigationOptions::default());
        if momentary {
            held.fired(MomentaryCommands::RotateView, FirePhase::Press);
        }
        let mut no_tool = NoTool;
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let current = shown_view.get().unwrap_or_else(|| {
                let mut view = CanvasView::new(room, Point::new(600.0, 450.0), 0.5);
                view.rotation = rotation;
                view.flip_x = flip_x;
                view
            });
            let mut reply = None;
            let queued = if asked_reset.get() { vec![ViewRequest::Command(ViewCommands::ResetRotation)] } else { Vec::new() };
            let shown = Canvas::new("Document").document(Size::new(1200.0, 900.0)).view(current).queued(&queued).show(ui, |ui, body| {
                if let Some(pass) = tool_pass(&body.env) {
                    asked_reset.set(false);
                    let mut half = pass.rect;
                    half.max.x = half.center().x;
                    ui.painter().rect_filled(pass.rect, 0.0, egui::Color32::WHITE);
                    ui.painter().rect_filled(half, 0.0, egui::Color32::BLACK);
                    reply = Some(if momentary {
                        ToolHost::new().momentary(&mut held).run(ui, &pass, &mut no_tool)
                    } else {
                        ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut())
                    });
                }
            });
            shown_view.set(Some(reply.and_then(|reply| reply.view).or(shown.output.view).unwrap_or(current)));
        });
        fixture.settle();
        Self { fixture, view, reset }
    }

    fn view(&self) -> CanvasView {
        self.view.get().expect("the canvas has shown a frame")
    }

    fn press(&mut self) -> Pos2 {
        let from = self.view().rect.center() + egui::vec2(100.0, 0.0);
        self.fixture.frame(vec![pointer::moved(from)]);
        self.fixture.frame_held(vec![pointer::press(from)]);
        from
    }

    fn start_drag(&mut self) -> Pos2 {
        let from = self.press();
        let to = from + egui::vec2(0.0, 60.0);
        self.fixture.frame(vec![pointer::moved(to)]);
        to
    }
}

#[trial]
fn a_reset_at_zero_ends_the_drag_but_turning_through_zero_keeps_it() {
    for momentary in [false, true] {
        let mut rig = Rig::new(0.0, false, momentary);
        rig.press();
        assert!(!red_vertices(&rig.fixture.frame_shapes()).is_empty());
        rig.reset.set(true);
        rig.fixture.frame(Vec::new());
        assert!(red_vertices(&rig.fixture.frame_shapes()).is_empty(), "even a reset at zero ends the compass");

        let mut rig = Rig::new(0.0, false, momentary);
        rig.fixture.hold(Modifiers::SHIFT);
        let from = rig.press();
        rig.fixture.frame(vec![pointer::moved(from + egui::vec2(0.0, -60.0))]);
        rig.fixture.frame(vec![pointer::moved(from)]);
        assert_eq!(rig.view().rotation, 0.0);
        assert!(!red_vertices(&rig.fixture.frame_shapes()).is_empty(), "a drag through zero keeps its compass");
        rig.fixture.frame(vec![pointer::moved(from + egui::vec2(0.0, 60.0))]);
        assert!(rig.view().rotation > 0.0, "the same drag continues beyond zero");
    }
}

fn red_vertices(shapes: &[Shape]) -> Vec<Pos2> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Mesh(mesh) => Some(
                mesh.vertices
                    .iter()
                    .filter(|vertex| {
                        let color = vertex.color;
                        color.a() > 200 && color.r() > color.g().saturating_add(60) && color.r() > color.b().saturating_add(60)
                    })
                    .map(|vertex| vertex.pos),
            ),
            _ => None,
        })
        .flatten()
        .collect()
}

#[trial]
fn the_drag_compass_follows_image_up_in_plain_and_flipped_views() {
    for momentary in [false, true] {
        for flip_x in [false, true] {
            for rotation in [-90.0, 0.0, 90.0, 180.0] {
                let mut rig = Rig::new(rotation, flip_x, momentary);
                assert!(red_vertices(&rig.fixture.frame_shapes()).is_empty(), "no compass before the drag");
                rig.start_drag();
                let shapes = rig.fixture.frame_shapes();
                let vertices = red_vertices(&shapes);
                assert!(!vertices.is_empty(), "the drag paints the red needle");
                let view = rig.view();
                let center = view.rect.center();
                let up = (view.to_screen(view.center + craft_behavior::kurbo::Vec2::new(0.0, -100.0)) - center).normalized();
                let tip = vertices.iter().max_by(|a, b| a.distance_sq(center).total_cmp(&b.distance_sq(center))).expect("the needle has vertices");
                assert!(((*tip - center).normalized() - up).length() < 0.02, "the red tip follows image up: {view:?}, {tip:?}");
                assert!(vertices.iter().any(|point| point.distance(center) < 8.0), "the needle begins at the view centre");
                assert!(
                    shapes.iter().any(|shape| matches!(shape, Shape::Circle(circle)
                    if circle.center.distance(center) < 0.5 && circle.radius > 2.0 && circle.radius < 10.0
                    && circle.stroke.color.r() < 20 && circle.stroke.color.g() < 20 && circle.stroke.color.b() < 20)),
                    "a black ring marks the centre"
                );
                assert!(
                    shapes.iter().any(|shape| matches!(shape, Shape::Mesh(mesh)
                    if mesh.vertices.iter().filter(|vertex| vertex.color == egui::Color32::WHITE
                        && vertex.pos.distance(center) < 40.0).count() >= 16)),
                    "the eight-point white rose reads over the dark image"
                );
            }
        }
    }
}

#[trial]
fn the_drag_compass_disappears_on_release_escape_and_reset() {
    for momentary in [false, true] {
        for ending in ["release", "escape", "reset"] {
            let mut rig = Rig::new(30.0, false, momentary);
            let to = rig.start_drag();
            assert!(!red_vertices(&rig.fixture.frame_shapes()).is_empty());
            match ending {
                "release" => {
                    rig.fixture.frame(vec![pointer::release(to)]);
                }
                "escape" => {
                    rig.fixture.key(Key::Escape, Modifiers::NONE);
                }
                "reset" => {
                    rig.reset.set(true);
                    rig.fixture.frame(Vec::<Event>::new());
                }
                _ => unreachable!(),
            }
            assert!(red_vertices(&rig.fixture.frame_shapes()).is_empty(), "the compass is gone after {ending}, momentary={momentary}");
            if ending == "reset" {
                assert_eq!(rig.view().rotation, 0.0);
                rig.fixture.frame(vec![pointer::moved(to + egui::vec2(10.0, 20.0))]);
                assert_eq!(rig.view().rotation, 0.0, "the held press cannot resume the cancelled rotation");
            }
        }
    }
}
