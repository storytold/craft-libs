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

/// What the rig starts from: a `document` of that size at `zoom` about its centre, the view kept inside the
/// document's edges unless `overscroll`, the tool handed to the host by value or `borrowed`.
struct Setup {
    document: Size,
    zoom: f64,
    overscroll: bool,
    borrowed: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Self { document: Size::new(4000.0, 4000.0), zoom: 1.0, overscroll: false, borrowed: false }
    }
}

impl Rig {
    fn new() -> Self {
        Self::with(Setup::default())
    }

    fn with(setup: Setup) -> Self {
        let Setup { document, zoom, overscroll, borrowed } = setup;
        let mut options = NavigationOptions::default();
        options.animated_zoom = true;
        options.zoom_clicked_point_to_center = false;
        options.overscroll = overscroll;
        let middle = Point::new(document.width / 2.0, document.height / 2.0);
        let mut tool: Box<dyn CanvasTool> = Box::new(ZoomTool::new(options));
        let (view, space) = (Rc::new(Cell::new(None::<CanvasView>)), Rc::new(Cell::new(None::<CanvasSpace>)));
        let momentary = Rc::new(RefCell::new(Momentary::new(options)));
        let queued = Rc::new(RefCell::new(Vec::new()));
        let (kept_view, kept_space) = (Rc::clone(&view), Rc::clone(&space));
        let (set, asked) = (Rc::clone(&momentary), Rc::clone(&queued));
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let current = kept_view.get().unwrap_or_else(|| CanvasView::new(room, middle, zoom));
            let mut reply = None;
            let requests = std::mem::take(&mut *asked.borrow_mut());
            let canvas = Canvas::new("Document").document(document).navigation(options).view(current);
            let shown = canvas.queued(&requests).show(ui, |ui, body| {
                if let Some(pass) = tool_pass(&body.env) {
                    let mut lends = set.borrow_mut();
                    let host = ToolHost::new().momentary(&mut lends);
                    reply = Some(if borrowed {
                        // The app hands the tool it keeps by reference: the host sees `&mut T` as the tool.
                        let mut kept: &mut dyn CanvasTool = &mut *tool;
                        host.run(ui, &pass, &mut kept)
                    } else {
                        host.run(ui, &pass, &mut *tool)
                    });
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

    /// An Alt+click off the middle, then two frames so the step has begun to move (it speeds up from rest): the clicked
    /// point, the document point under it and the zoom before the click.
    fn alt_click(&mut self) -> (Pos2, Point, f64) {
        let before = self.view.get().expect("the canvas ran");
        let at = before.rect.center() + Vec2::new(-90.0, 60.0);
        let doc = before.to_doc(at);
        self.fixture.hold(Modifiers::ALT).frame_held(vec![pointer::moved(at)]);
        self.fixture.frame_held(vec![pointer::press(at)]).frame_held(vec![pointer::release(at)]);
        self.fixture.frame(vec![]).frame(vec![]);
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

#[trial]
fn letting_go_of_alt_after_fit_on_screen_replaced_the_step_at_the_same_zoom_leaves_the_fits_ease() {
    // A small document at 200%: the step out lands at 100%, and Fit on Screen stops at its 100% ceiling, centred.
    let mut rig = Rig::with(Setup { document: Size::new(300.0, 200.0), zoom: 2.0, overscroll: true, ..Setup::default() });
    let (_, _, from) = rig.alt_click();
    assert!(rig.between(from), "the Alt+click step eases out: {:?}", rig.space());
    let step = rig.space().target();
    rig.queued.borrow_mut().push(ViewRequest::Command(ViewCommands::FitOnScreen));
    rig.fixture.frame(vec![]).frame(vec![]);
    let fit = rig.space().target();
    assert!(rig.space().easing(), "Fit on Screen replaces the step with its own ease: {:?}", rig.space());
    assert_eq!(fit.zoom, step.zoom, "the fit keeps the step's zoom");
    assert_ne!(fit.center, step.center, "the fit moves the centre");

    rig.fixture.hold(Modifiers::NONE).frame(vec![]);
    rig.fixture.frame(vec![]);
    let space = rig.space();
    assert!(space.easing(), "letting go of Alt leaves the fit's ease running: {space:?}");
    assert_eq!(space.target().center, fit.center, "toward the fit's target");
}

#[trial]
fn letting_go_of_alt_with_the_hand_lent_ends_the_step_of_a_tool_the_app_lends_by_reference() {
    let mut rig = Rig::with(Setup { borrowed: true, ..Setup::default() });
    let (at, doc, from) = rig.alt_click();
    rig.momentary.borrow_mut().fired(MomentaryCommands::Hand, FirePhase::Press);
    rig.fixture.frame(vec![]);
    assert!(rig.between(from), "lending the Hand leaves the step easing: {:?}", rig.space());

    rig.fixture.hold(Modifiers::NONE).frame(vec![]);
    rig.fixture.frame(vec![]);
    assert!(rig.landed(at, doc), "letting go of Alt with the Hand lent ends the step of a borrowed tool: {:?}", rig.space());
}

/// Two documents side by side behind the one Zoom tool the app runs for every canvas, Animated Zoom on and full
/// motion: the left canvas runs first in each frame, the right one after. Keeps each canvas's view and space.
struct Pair {
    fixture: Fixture,
    views: Rc<RefCell<[Option<CanvasView>; 2]>>,
    spaces: Rc<RefCell<[Option<CanvasSpace>; 2]>>,
}

impl Pair {
    fn new() -> Self {
        let document = Size::new(4000.0, 4000.0);
        let mut options = NavigationOptions::default();
        options.animated_zoom = true;
        options.zoom_clicked_point_to_center = false;
        let middle = Point::new(document.width / 2.0, document.height / 2.0);
        let tool: Rc<RefCell<Box<dyn CanvasTool>>> = Rc::new(RefCell::new(Box::new(ZoomTool::new(options))));
        let (views, spaces) = (Rc::new(RefCell::new([None; 2])), Rc::new(RefCell::new([None; 2])));
        let (kept_views, kept_spaces) = (Rc::clone(&views), Rc::clone(&spaces));
        let mut fixture = Fixture::new(move |ui| {
            ui.columns(2, |columns| {
                for (i, (ui, name)) in columns.iter_mut().zip(["Left", "Right"]).enumerate() {
                    let room = ui.available_rect_before_wrap();
                    let current = kept_views.borrow()[i].unwrap_or_else(|| CanvasView::new(room, middle, 1.0));
                    let mut reply = None;
                    let canvas = Canvas::new(name).document(document).navigation(options).view(current);
                    let shown = canvas.show(ui, |ui, body| {
                        if let Some(pass) = tool_pass(&body.env) {
                            reply = Some(ToolHost::new().run(ui, &pass, &mut **tool.borrow_mut()));
                        }
                    });
                    kept_views.borrow_mut()[i] = Some(reply.and_then(|reply| reply.view).or(shown.output.view).unwrap_or(current));
                    kept_spaces.borrow_mut()[i] = shown.output.space;
                }
            });
        });
        fixture.motion(MotionMode::Full);
        fixture.settle();
        Self { fixture, views, spaces }
    }

    fn space(&self, i: usize) -> CanvasSpace {
        self.spaces.borrow()[i].expect("a canvas given a view publishes its space")
    }

    /// An Alt+click off the middle of canvas `i`, then two frames so the step has begun to move: the clicked point,
    /// the document point under it and the zoom before the click.
    fn alt_click(&mut self, i: usize) -> (Pos2, Point, f64) {
        let before = self.views.borrow()[i].expect("the canvas ran");
        let at = before.rect.center() + Vec2::new(-40.0, 30.0);
        let doc = before.to_doc(at);
        self.fixture.hold(Modifiers::ALT).frame_held(vec![pointer::moved(at)]);
        self.fixture.frame_held(vec![pointer::press(at)]).frame_held(vec![pointer::release(at)]);
        self.fixture.frame(vec![]).frame(vec![]);
        (at, doc, before.zoom)
    }
}

#[trial]
fn letting_go_of_alt_ends_the_step_on_its_own_canvas_while_another_canvas_runs_the_same_tool() {
    // The clicked canvas runs before the other one (left) and after it (right).
    for clicked in 0..2 {
        let mut pair = Pair::new();
        let (at, doc, from) = pair.alt_click(clicked);
        pair.fixture.frame(vec![]);
        let space = pair.space(clicked);
        assert!(space.easing() && space.view.zoom < from && space.view.zoom > space.target().zoom, "canvas {clicked}'s step eases out: {space:?}");
        let other = pair.space(1 - clicked);
        assert!(!other.easing() && other.view.zoom == from, "the other canvas keeps its view: {other:?}");

        pair.fixture.hold(Modifiers::NONE).frame(vec![]);
        pair.fixture.frame(vec![]);
        let (space, ppp) = (pair.space(clicked), pair.fixture.ctx().pixels_per_point());
        assert!(
            !space.easing() && space.view.zoom == space.target().zoom && space.view.to_screen(doc).distance(at) * ppp <= 1.0,
            "letting go of Alt ends canvas {clicked}'s step at its target: {space:?}"
        );
    }
}
