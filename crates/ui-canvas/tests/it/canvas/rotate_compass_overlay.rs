//! The Rotate View drag's compass stays at the view centre and points to the image's top (#18742).

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::canvas::{
    Canvas, Momentary, MomentaryCommands, MomentaryShift, NavigationOptions, NoTool, RotateViewOverlay, RotateViewTool, ShowReadouts, ToolHost,
    ToolReadout, ViewCommands, ViewRequest, tool_pass,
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

fn collect_texts(shapes: &[Shape], out: &mut Vec<(Pos2, String)>) {
    for shape in shapes {
        match shape {
            Shape::Text(text) => out.push((text.pos, text.galley.job.text.clone())),
            Shape::Vec(v) => collect_texts(v, out),
            _ => {}
        }
    }
}

fn angle_guide_red_segments(shapes: &[Shape]) -> Vec<[Pos2; 2]> {
    let is_red = |c: egui::Color32| c.a() > 200 && c.r() > c.g().saturating_add(60) && c.r() > c.b().saturating_add(60);
    let mut out = Vec::new();
    for shape in shapes {
        match shape {
            Shape::LineSegment { points, stroke } if is_red(stroke.color) => out.push(*points),
            Shape::Path(path) if path.points.len() == 2 && matches!(path.stroke.color, egui::epaint::ColorMode::Solid(c) if is_red(c)) => {
                out.push([path.points[0], path.points[1]]);
            }
            Shape::Vec(v) => out.extend(angle_guide_red_segments(v)),
            _ => {}
        }
    }
    out
}

#[trial]
fn angle_guide_overlay_replaces_compass_and_pointer_readout_for_selected_and_momentary() {
    for momentary in [false, true] {
        for flip_x in [false, true] {
            let view = Rc::new(Cell::new(None::<CanvasView>));
            let last_readout = Rc::new(RefCell::new(None::<ToolReadout>));
            let (shown_view, shown_readout) = (Rc::clone(&view), Rc::clone(&last_readout));
            let tool = Rc::new(RefCell::new(RotateViewTool::default().overlay(RotateViewOverlay::AngleGuide)));
            let mut held =
                Momentary::new(NavigationOptions::default()).shift(MomentaryShift::RotateView).rotate_overlay(RotateViewOverlay::AngleGuide);
            if momentary {
                held.fired(MomentaryCommands::RotateView, FirePhase::Press);
            }
            let mut no_tool = NoTool;
            let mut fixture = Fixture::new(move |ui| {
                let room = ui.available_rect_before_wrap();
                let current = shown_view.get().unwrap_or_else(|| {
                    let mut view = CanvasView::new(room, Point::new(600.0, 450.0), 0.5);
                    view.flip_x = flip_x;
                    view
                });
                let mut reply = None;
                let shown = Canvas::new("Document").document(Size::new(1200.0, 900.0)).view(current).show(ui, |ui, body| {
                    if let Some(pass) = tool_pass(&body.env) {
                        let r = if momentary {
                            ToolHost::new().momentary(&mut held).run(ui, &pass, &mut no_tool)
                        } else {
                            ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut())
                        };
                        *shown_readout.borrow_mut() = r.readout.clone();
                        reply = Some(r);
                    }
                });
                shown_view.set(Some(reply.and_then(|reply| reply.view).or(shown.output.view).unwrap_or(current)));
            });
            fixture.settle();
            let v0 = view.get().expect("canvas view");
            let center = v0.rect.center();
            let from = center + egui::vec2(100.0, 0.0);
            let to = from + egui::vec2(0.0, 60.0);
            fixture.frame(vec![pointer::moved(from)]);
            fixture.frame_held(vec![pointer::press(from)]);
            fixture.frame(vec![pointer::moved(to)]);
            let shapes = fixture.frame_shapes();
            assert!(red_vertices(&shapes).is_empty(), "angle guide must not paint the compass rose");
            assert!(last_readout.borrow().is_none(), "angle guide must not paint a pointer-tracking readout");
            let segs = angle_guide_red_segments(&shapes);
            assert!(!segs.is_empty(), "angle guide paints the red rotated-angle line");
            let cur = view.get().expect("rotated view");
            let expected_up = (cur.to_screen(cur.center + craft_behavior::kurbo::Vec2::new(0.0, -100.0)) - center).normalized();
            let seg = segs[0];
            let dir = (seg[1] - seg[0]).normalized();
            assert!((dir - expected_up).length() < 0.02, "red line follows image up: dir={dir:?} expected={expected_up:?}");
            let mut texts = Vec::new();
            collect_texts(&shapes, &mut texts);
            assert!(texts.iter().any(|(pos, t)| t.ends_with('°') && pos.distance(center) < 120.0), "degree readout appears beside pivot: {texts:?}");
            fixture.frame(vec![pointer::release(to)]);
            let after = fixture.frame_shapes();
            assert!(angle_guide_red_segments(&after).is_empty(), "angle guide hides on release");
        }
    }
}

fn angle_guide_arc_points(shapes: &[Shape], center: Pos2) -> Vec<Pos2> {
    let mut out = Vec::new();
    for shape in shapes {
        match shape {
            Shape::Path(path) if path.points.len() >= 7 => {
                // The connecting arc has radius ~38 pt around `center`.
                if path.points.iter().all(|p| (p.distance(center) - 38.0).abs() < 2.0) {
                    out.extend(path.points.iter().copied());
                }
            }
            Shape::Vec(v) => out.extend(angle_guide_arc_points(v, center)),
            _ => {}
        }
    }
    out
}

#[trial]
fn angle_guide_preserves_sweep_side_through_180_in_plain_and_flipped_views() {
    for flip_x in [false, true] {
        for direction in [-1.0_f64, 1.0_f64] {
            let view = Rc::new(Cell::new(None::<CanvasView>));
            let shown_view = Rc::clone(&view);
            let tool = Rc::new(RefCell::new(RotateViewTool::default().overlay(RotateViewOverlay::AngleGuide)));
            let mut fixture = Fixture::new(move |ui| {
                let room = ui.available_rect_before_wrap();
                let current = shown_view.get().unwrap_or_else(|| {
                    let mut view = CanvasView::new(room, Point::new(600.0, 450.0), 0.5);
                    view.flip_x = flip_x;
                    view
                });
                let mut reply = None;
                let shown = Canvas::new("Document").document(Size::new(1200.0, 900.0)).view(current).show(ui, |ui, body| {
                    if let Some(pass) = tool_pass(&body.env) {
                        reply = Some(ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()));
                    }
                });
                shown_view.set(Some(reply.and_then(|reply| reply.view).or(shown.output.view).unwrap_or(current)));
            });
            fixture.settle();
            let center = view.get().expect("canvas view").rect.center();
            let at_deg = |deg: f64| {
                let r = deg.to_radians();
                center + egui::vec2((r.sin() * 100.0) as f32, (-r.cos() * 100.0) as f32)
            };
            fixture.hold(Modifiers::SHIFT);
            let p0 = at_deg(0.0);
            fixture.frame(vec![pointer::moved(p0)]);
            fixture.frame_held(vec![pointer::press(p0)]);
            fixture.frame(vec![pointer::moved(at_deg(direction * 90.0))]);

            for step in [165.0_f64, 180.0_f64] {
                fixture.frame(vec![pointer::moved(at_deg(direction * step))]);
                let shapes = fixture.frame_shapes();
                let arc_pts = angle_guide_arc_points(&shapes, center);
                assert!(!arc_pts.is_empty(), "arc painted at {}° (flip_x={flip_x})", direction * step);
                // Interior arc points (excluding endpoints near x == center.x) must lie on the swept screen side.
                let interior: Vec<Pos2> = arc_pts.into_iter().filter(|p| (p.x - center.x).abs() > 1.0).collect();
                assert!(!interior.is_empty(), "arc has interior points on swept side at {}° (flip_x={flip_x})", direction * step);
                if direction > 0.0 {
                    assert!(
                        interior.iter().all(|p| p.x > center.x),
                        "CW arc lies right of center at {}° (flip_x={flip_x}): {interior:?}",
                        direction * step
                    );
                } else {
                    assert!(
                        interior.iter().all(|p| p.x < center.x),
                        "CCW arc lies left of center at {}° (flip_x={flip_x}): {interior:?}",
                        direction * step
                    );
                }

                let mut texts = Vec::new();
                collect_texts(&shapes, &mut texts);
                let (label_pos, text) = texts.iter().find(|(pos, t)| t.ends_with('°') && pos.distance(center) < 120.0).expect("degree label");
                if step == 180.0 {
                    assert!(text == "180°" || text == "-180°", "unexpected 180° label: {text}");
                } else {
                    assert!(text == "165°" || text == "-165°", "unexpected 165° label: {text}");
                }
                if direction > 0.0 {
                    assert!(
                        label_pos.x < center.x,
                        "label stays left of center opposite CW sweep at {}° (flip_x={flip_x}): {label_pos:?}",
                        direction * step
                    );
                } else {
                    assert!(
                        label_pos.x > center.x,
                        "label stays right of center opposite CCW sweep at {}° (flip_x={flip_x}): {label_pos:?}",
                        direction * step
                    );
                }
            }
            fixture.frame(vec![pointer::release(at_deg(direction * 180.0))]);
        }
    }
}

#[trial]
fn angle_guide_hides_degree_label_when_show_readouts_is_false() {
    let view = Rc::new(Cell::new(None::<CanvasView>));
    let shown_view = Rc::clone(&view);
    let tool = Rc::new(RefCell::new(RotateViewTool::default().overlay(RotateViewOverlay::AngleGuide)));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let current = shown_view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), 0.5));
        let mut reply = None;
        let shown = Canvas::new("Document").document(Size::new(1200.0, 900.0)).view(current).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()));
            }
        });
        shown_view.set(Some(reply.and_then(|reply| reply.view).or(shown.output.view).unwrap_or(current)));
    });
    fixture.root_value(ShowReadouts(false));
    fixture.settle();
    let center = view.get().expect("canvas view").rect.center();
    let from = center + egui::vec2(100.0, 0.0);
    let to = from + egui::vec2(0.0, 60.0);
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame_held(vec![pointer::press(from)]);
    fixture.frame(vec![pointer::moved(to)]);
    let shapes = fixture.frame_shapes();
    assert!(!angle_guide_red_segments(&shapes).is_empty(), "red rotated-angle line still paints");
    assert!(!angle_guide_arc_points(&shapes, center).is_empty(), "connecting arc still paints");
    let mut texts = Vec::new();
    collect_texts(&shapes, &mut texts);
    assert!(!texts.iter().any(|(_, t)| t.ends_with('°')), "degree label must stay hidden while ShowReadouts(false): {texts:?}");
    fixture.frame(vec![pointer::release(to)]);
}

#[trial]
fn angle_guide_follows_view_command_during_resting_drag() {
    let view = Rc::new(Cell::new(None::<CanvasView>));
    let step_cw = Rc::new(Cell::new(false));
    let (shown_view, queued_cw) = (Rc::clone(&view), Rc::clone(&step_cw));
    let tool = Rc::new(RefCell::new(RotateViewTool::default().overlay(RotateViewOverlay::AngleGuide)));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let current = shown_view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), 0.5));
        let mut reply = None;
        let queued = if queued_cw.take() { vec![ViewRequest::Command(ViewCommands::RotateClockwise)] } else { Vec::new() };
        let shown = Canvas::new("Document").document(Size::new(1200.0, 900.0)).view(current).queued(&queued).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()));
            }
        });
        shown_view.set(Some(reply.and_then(|reply| reply.view).or(shown.output.view).unwrap_or(current)));
    });
    fixture.settle();
    let center = view.get().expect("canvas view").rect.center();
    let from = center + egui::vec2(100.0, 0.0);
    let to = from + egui::vec2(0.0, 60.0);
    fixture.hold(Modifiers::SHIFT);
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame_held(vec![pointer::press(from)]);
    fixture.frame(vec![pointer::moved(to)]);
    let rot_before = view.get().expect("rotated view").rotation;

    // Queue RotateClockwise while the pointer rests.
    step_cw.set(true);
    fixture.frame(Vec::new());
    let rot_after = view.get().expect("stepped view").rotation;
    assert!((rot_after - rot_before - 15.0).abs() < 0.01, "view command stepped rotation: before={rot_before} after={rot_after}");

    let shapes = fixture.frame_shapes();
    let segs = angle_guide_red_segments(&shapes);
    assert!(!segs.is_empty(), "red rotated line stays visible");
    let cur = view.get().expect("stepped view");
    let expected_up = (cur.to_screen(cur.center + craft_behavior::kurbo::Vec2::new(0.0, -100.0)) - center).normalized();
    let dir = (segs[0][1] - segs[0][0]).normalized();
    assert!((dir - expected_up).length() < 0.02, "red line follows stepped view: dir={dir:?} expected={expected_up:?}");

    let mut texts = Vec::new();
    collect_texts(&shapes, &mut texts);
    let expected_text = format!("{}°", rot_after.round() as i32);
    assert!(texts.iter().any(|(pos, t)| t == &expected_text && pos.distance(center) < 120.0), "degree label updated to {expected_text}: {texts:?}");
    fixture.frame(vec![pointer::release(to)]);
}

#[trial]
fn changing_overlay_during_resting_drag_keeps_started_overlay_until_next_drag() {
    for momentary in [false, true] {
        for (start_overlay, next_overlay) in
            [(RotateViewOverlay::Compass, RotateViewOverlay::AngleGuide), (RotateViewOverlay::AngleGuide, RotateViewOverlay::Compass)]
        {
            let view = Rc::new(Cell::new(None::<CanvasView>));
            let last_readout = Rc::new(RefCell::new(None::<ToolReadout>));
            let desired = Rc::new(Cell::new(start_overlay));
            let (shown_view, shown_readout, shown_overlay) = (Rc::clone(&view), Rc::clone(&last_readout), Rc::clone(&desired));
            let tool = Rc::new(RefCell::new(RotateViewTool::default().overlay(start_overlay)));
            let mut held = Momentary::new(NavigationOptions::default()).rotate_overlay(start_overlay);
            if momentary {
                held.fired(MomentaryCommands::RotateView, FirePhase::Press);
            }
            let mut no_tool = NoTool;
            let mut fixture = Fixture::new(move |ui| {
                let room = ui.available_rect_before_wrap();
                let current = shown_view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), 0.5));
                let mut reply = None;
                let overlay = shown_overlay.get();
                let shown = Canvas::new("Document").document(Size::new(1200.0, 900.0)).view(current).show(ui, |ui, body| {
                    if let Some(pass) = tool_pass(&body.env) {
                        let r = if momentary {
                            held.set_rotate_overlay(overlay);
                            ToolHost::new().momentary(&mut held).run(ui, &pass, &mut no_tool)
                        } else {
                            let mut tool = tool.borrow_mut();
                            tool.set_overlay(overlay);
                            ToolHost::new().run(ui, &pass, &mut *tool)
                        };
                        *shown_readout.borrow_mut() = r.readout.clone();
                        reply = Some(r);
                    }
                });
                shown_view.set(Some(reply.and_then(|reply| reply.view).or(shown.output.view).unwrap_or(current)));
            });
            fixture.settle();
            let center = view.get().expect("canvas view").rect.center();
            let from = center + egui::vec2(100.0, 0.0);
            let to = from + egui::vec2(0.0, 60.0);
            fixture.frame(vec![pointer::moved(from)]);
            fixture.frame_held(vec![pointer::press(from)]);
            fixture.frame(vec![pointer::moved(to)]);

            // Switch overlay while the drag is resting.
            desired.set(next_overlay);
            fixture.frame(Vec::new());
            let shapes = fixture.frame_shapes();
            let mut texts = Vec::new();
            collect_texts(&shapes, &mut texts);
            let has_pivot_label = texts.iter().any(|(pos, t)| t.ends_with('°') && pos.distance(center) < 120.0);
            match start_overlay {
                RotateViewOverlay::Compass => {
                    assert!(!red_vertices(&shapes).is_empty(), "active drag keeps compass rose");
                    assert!(angle_guide_red_segments(&shapes).is_empty(), "active drag does not paint angle guide");
                    assert!(last_readout.borrow().is_some(), "active compass drag keeps pointer readout");
                    assert!(!has_pivot_label, "active compass drag does not add pivot label");
                }
                RotateViewOverlay::AngleGuide => {
                    assert!(red_vertices(&shapes).is_empty(), "active drag does not paint compass rose");
                    assert!(!angle_guide_red_segments(&shapes).is_empty(), "active drag keeps angle guide");
                    assert!(last_readout.borrow().is_none(), "active angle guide drag keeps no pointer readout");
                    assert!(has_pivot_label, "active angle guide drag keeps pivot label");
                }
                _ => unreachable!(),
            }

            // Finish the first drag, then start a second drag and verify the new overlay is in effect.
            fixture.frame(vec![pointer::release(to)]);
            fixture.frame(vec![pointer::moved(from)]);
            fixture.frame_held(vec![pointer::press(from)]);
            fixture.frame(vec![pointer::moved(to)]);
            let shapes2 = fixture.frame_shapes();
            match next_overlay {
                RotateViewOverlay::Compass => {
                    assert!(!red_vertices(&shapes2).is_empty(), "next drag uses compass rose");
                    assert!(last_readout.borrow().is_some(), "next drag uses pointer readout");
                }
                RotateViewOverlay::AngleGuide => {
                    assert!(red_vertices(&shapes2).is_empty(), "next drag suppresses compass rose");
                    assert!(!angle_guide_red_segments(&shapes2).is_empty(), "next drag uses angle guide");
                    assert!(last_readout.borrow().is_none(), "next drag suppresses pointer readout");
                }
                _ => unreachable!(),
            }
            fixture.frame(vec![pointer::release(to)]);
        }
    }
}
