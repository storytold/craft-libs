//! Letting go of Alt while the Zoom tool's Alt+click zoom-out step eases shows the step's target at once
//! (photocraft#18685), while a momentary tool is lent too; a Shift tap, a pointer move or a view command's ease that
//! replaced the step does not.

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, MotionMode};
use craft_ui::canvas::{
    Canvas, CanvasSpace, CanvasTool, Momentary, MomentaryCommands, NavigationOptions, ToolHost, ViewCommands, ViewRequest, ZoomTool, tool_pass,
};
use craft_ui::contract::ShowContainer as _;
use craft_ui::runtime::commands::FirePhase;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Modifiers, Pos2, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The selected Zoom tool behind a host on a large document, Animated Zoom on and full motion, keeping the app's view
/// and the space the canvas showed in its last pass. The host has a momentary set, and the canvas takes the view
/// requests queued for the next frame.
struct Rig {
    fixture: Fixture,
    view: Rc<Cell<Option<CanvasView>>>,
    space: Rc<Cell<Option<CanvasSpace>>>,
    momentary: Rc<RefCell<Momentary>>,
    queued: Rc<RefCell<Vec<ViewRequest>>>,
}

impl Rig {
    fn new() -> Self {
        let mut options = NavigationOptions::default();
        options.animated_zoom = true;
        options.zoom_clicked_point_to_center = false;
        let mut tool: Box<dyn CanvasTool> = Box::new(ZoomTool::new(options));
        let (view, space) = (Rc::new(Cell::new(None::<CanvasView>)), Rc::new(Cell::new(None::<CanvasSpace>)));
        let momentary = Rc::new(RefCell::new(Momentary::new(options)));
        let queued = Rc::new(RefCell::new(Vec::new()));
        let (kept_view, kept_space) = (Rc::clone(&view), Rc::clone(&space));
        let (set, asked) = (Rc::clone(&momentary), Rc::clone(&queued));
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let current = kept_view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(2000.0, 2000.0), 1.0));
            let mut reply = None;
            let requests = std::mem::take(&mut *asked.borrow_mut());
            let canvas = Canvas::new("Document").document(Size::new(4000.0, 4000.0)).navigation(options).view(current);
            let shown = canvas.queued(&requests).show(ui, |ui, body| {
                if let Some(pass) = tool_pass(&body.env) {
                    reply = Some(ToolHost::new().momentary(&mut set.borrow_mut()).run(ui, &pass, &mut *tool));
                }
            });
            kept_view.set(Some(reply.and_then(|reply| reply.view).or(shown.output.view).unwrap_or(current)));
            kept_space.set(shown.output.space);
        });
        fixture.motion(MotionMode::Full);
        fixture.settle();
        Self { fixture, view, space, momentary, queued }
    }

    fn space(&self) -> CanvasSpace {
        self.space.get().expect("a canvas given a view publishes its space")
    }

    /// An Alt+click off the middle, then one frame so the step eases: the clicked point, the document point under it
    /// and the zoom before the click.
    fn alt_click(&mut self) -> (Pos2, Point, f64) {
        let before = self.view.get().expect("the canvas ran");
        let at = before.rect.center() + Vec2::new(-90.0, 60.0);
        let doc = before.to_doc(at);
        self.fixture.hold(Modifiers::ALT).frame_held(vec![pointer::moved(at)]);
        self.fixture.frame_held(vec![pointer::press(at)]).frame_held(vec![pointer::release(at)]);
        self.fixture.frame(vec![]);
        (at, doc, before.zoom)
    }

    /// The step eases: the zoom on screen lies strictly between the zoom before the click and the smaller target.
    fn between(&self, from: f64) -> bool {
        let space = self.space();
        space.easing() && space.view.zoom < from && space.view.zoom > space.target().zoom
    }

    /// The step shows its target, with the clicked document point still under the click.
    fn landed(&self, at: Pos2, doc: Point) -> bool {
        let (space, ppp) = (self.space(), self.fixture.ctx().pixels_per_point());
        !space.easing() && space.view.zoom == space.target().zoom && space.view.to_screen(doc).distance(at) * ppp <= 1.0
    }
}

#[trial]
fn letting_go_of_alt_mid_step_shows_the_target_on_the_next_frame_with_the_same_anchor() {
    let mut rig = Rig::new();
    let (at, doc, from) = rig.alt_click();
    assert!(rig.between(from), "the Alt+click step eases out: {:?}", rig.space());
    let target = rig.space().target();

    rig.fixture.hold(Modifiers::NONE).frame(vec![]);
    rig.fixture.frame(vec![]);
    assert!(rig.landed(at, doc), "letting go of Alt ends the step at its target: {:?}", rig.space());
    assert_eq!(rig.space().target().zoom, target.zoom, "the step's target, not another zoom");
}

#[trial]
fn while_alt_stays_held_the_step_keeps_easing() {
    let mut rig = Rig::new();
    let (at, doc, from) = rig.alt_click();
    rig.fixture.frame(vec![]).frame(vec![]);
    assert!(rig.between(from), "with Alt held the step is still between start and target: {:?}", rig.space());
    let mut frames = 0;
    while rig.space().easing() {
        rig.fixture.frame(vec![]);
        frames += 1;
        assert!(frames < 240, "the ease ends");
    }
    assert!(rig.landed(at, doc), "the step lands at its target");
}

#[trial]
fn a_shift_tap_or_a_pointer_move_during_the_step_does_not_end_it() {
    let mut rig = Rig::new();
    let (_, _, from) = rig.alt_click();
    rig.fixture.hold(Modifiers::ALT | Modifiers::SHIFT).frame(vec![]);
    rig.fixture.hold(Modifiers::ALT).frame(vec![]).frame(vec![]);
    assert!(rig.between(from), "a Shift tap leaves the step easing: {:?}", rig.space());

    let mut rig = Rig::new();
    let (at, _, from) = rig.alt_click();
    rig.fixture.frame(vec![pointer::moved(at + Vec2::new(30.0, 0.0))]).frame(vec![]);
    assert!(rig.between(from), "a pointer move leaves the step easing: {:?}", rig.space());
}

#[trial]
fn letting_go_of_alt_after_a_view_command_replaced_the_step_leaves_the_commands_ease() {
    let mut rig = Rig::new();
    let (_, _, from) = rig.alt_click();
    assert!(rig.between(from), "the Alt+click step eases out: {:?}", rig.space());
    let step = rig.space().target();
    rig.queued.borrow_mut().push(ViewRequest::Command(ViewCommands::ZoomIn));
    rig.fixture.frame(vec![]).frame(vec![]);
    let command = rig.space().target();
    assert!(rig.space().easing() && command.zoom > step.zoom, "Zoom In replaces the step with its own ease: {:?}", rig.space());

    rig.fixture.hold(Modifiers::NONE).frame(vec![]);
    rig.fixture.frame(vec![]);
    let space = rig.space();
    assert!(space.easing(), "letting go of Alt leaves the command's ease running: {space:?}");
    assert_eq!(space.target().zoom, command.zoom, "toward the command's target");
}

#[trial]
fn letting_go_of_alt_while_the_momentary_hand_is_lent_still_ends_the_step() {
    let mut rig = Rig::new();
    let (at, doc, from) = rig.alt_click();
    rig.momentary.borrow_mut().fired(MomentaryCommands::Hand, FirePhase::Press);
    rig.fixture.frame(vec![]);
    assert!(rig.between(from), "lending the Hand leaves the step easing: {:?}", rig.space());

    rig.fixture.hold(Modifiers::NONE).frame(vec![]);
    rig.fixture.frame(vec![]);
    assert!(rig.landed(at, doc), "letting go of Alt with the Hand lent ends the step at its target: {:?}", rig.space());
}
