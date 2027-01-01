//! Rotate All Windows exposes a checkbox and reports only the tool's absolute drag angles (#18739).

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CancelReason, CanvasView, GesturePhase, Mixed};
use craft_ui::canvas::{
    Canvas, CanvasTool, Momentary, MomentaryCommands, NavigateBar, NavigationOptions, NoTool, RotateViewTool, ToolAction, ToolContext, ToolHost,
    ToolHostResponse, ToolPath, ToolPointer, tool_pass,
};
use craft_ui::contract::{Bind, Role, ShowContainer as _};
use craft_ui::primitives::Draw;
use craft_ui::runtime::commands::FirePhase;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Pos2, Rect};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[trial]
fn rotation_checkbox_is_named_after_reset_and_changes_the_default_off_option() {
    let options = Rc::new(RefCell::new(NavigationOptions::default()));
    let shown = Rc::clone(&options);
    let mut view = CanvasView::new(Rect::NOTHING, Point::new(1500.0, 1000.0), 0.25);
    let mut fixture = Fixture::new(move |ui| {
        let mut options = shown.borrow_mut();
        NavigateBar::rotate_view(Bind::bound(&mut view)).rotation_options(&mut options).show(ui);
        Canvas::new("Document").document(Size::new(3000.0, 2000.0)).view(Bind::bound(&mut view)).navigation(*options).show(ui, |_, _| {});
    });
    fixture.room(egui::vec2(1000.0, 500.0)).window(egui::vec2(1000.0, 500.0)).settle();
    let checkbox = fixture.by_label("Rotate All Windows").expect("the named checkbox");
    let reset = fixture.by_label("Reset View").expect("Reset View");
    assert_eq!(fixture.tree().role_of(checkbox.node), Some(Role::CHECK_BOX));
    assert_eq!(fixture.tree().toggled_of(checkbox.node), Some(Mixed::Same(false)));
    assert!(checkbox.rect.left() > reset.rect.right(), "the checkbox follows Reset View");
    assert!(!options.borrow().rotate_all_windows);
    assert!(!fixture.tree().is_disabled_key(reset.node), "Reset View remains available at zero");
    fixture.click(&checkbox).idle(2);
    assert!(options.borrow().rotate_all_windows);
    let checkbox = fixture.by_label("Rotate All Windows").expect("the checked checkbox");
    assert_eq!(fixture.tree().toggled_of(checkbox.node), Some(Mixed::Same(true)));
    let reset = fixture.by_label("Reset View").expect("Reset View");
    assert!(!fixture.tree().is_disabled_key(reset.node), "other windows may need resetting while this view is upright");
    // A clicked control's tooltip stays hidden until the pointer leaves it.
    fixture.frame(vec![pointer::moved(Pos2::new(980.0, 480.0))]);
    fixture.frame(vec![pointer::moved(checkbox.center())]).advance(1.0).settle();
    assert!(fixture.texts().iter().any(|run| run.text.contains("Rotate all open document windows")), "the checkbox explains the tool's scope");
}

struct Rig {
    fixture: Fixture,
    view: Rc<Cell<Option<CanvasView>>>,
    angle: Rc<Cell<Option<f64>>>,
    events: Rc<RefCell<Vec<ToolHostResponse>>>,
}

impl Rig {
    fn new(momentary: bool, rotation: f64) -> Self {
        let view = Rc::new(Cell::new(None::<CanvasView>));
        let angle = Rc::new(Cell::new(None));
        let events = Rc::new(RefCell::new(Vec::new()));
        let shown_events = Rc::clone(&events);
        let (shown_view, shown_angle) = (Rc::clone(&view), Rc::clone(&angle));
        let mut rotate = RotateViewTool::default();
        let mut none = NoTool;
        let mut held = Momentary::new(NavigationOptions::default());
        if momentary {
            held.fired(MomentaryCommands::RotateView, FirePhase::Press);
        }
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_view
                .get()
                .unwrap_or_else(|| CanvasView::new(ui.available_rect_before_wrap(), Point::new(1500.0, 1000.0), 0.25).rotation(rotation));
            let mut reply = None;
            let shown = Canvas::new("Document").document(Size::new(3000.0, 2000.0)).view(current).show(ui, |ui, body| {
                if let Some(pass) = tool_pass(&body.env) {
                    reply = Some(if momentary {
                        ToolHost::new().momentary(&mut held).run(ui, &pass, &mut none)
                    } else {
                        ToolHost::new().run(ui, &pass, &mut rotate)
                    });
                }
            });
            let reply = reply.unwrap_or_default();
            shown_angle.set(reply.rotation);
            if reply.gesture.is_some() || reply.cancelled || reply.rotation.is_some() {
                shown_events.borrow_mut().push(reply.clone());
            }
            shown_view.set(Some(reply.view.or(shown.output.view).unwrap_or(current)));
        });
        fixture.settle();
        Self { fixture, view, angle, events }
    }

    fn at(&self, degrees: f32) -> Pos2 {
        self.view.get().expect("the canvas's view").rect.center() + egui::vec2(degrees.to_radians().cos(), degrees.to_radians().sin()) * 100.0
    }

    fn press(&mut self) {
        let at = self.at(0.0);
        self.fixture.frame(vec![pointer::moved(at)]).frame_held(vec![pointer::press(at)]);
    }
}

#[trial]
fn a_drag_reports_its_absolute_angle_including_the_final_release_position() {
    for momentary in [false, true] {
        let mut rig = Rig::new(momentary, 0.0);
        rig.press();
        assert_eq!(rig.angle.get(), None, "a plain press changes no other window");
        let at = rig.at(-30.0);
        rig.fixture.frame(vec![pointer::moved(at)]);
        assert!((rig.angle.get().expect("the drag's angle") + 30.0).abs() < 0.01);
        let at = rig.at(-60.0);
        rig.fixture.frame(vec![pointer::release(at)]);
        assert!((rig.angle.get().expect("the final angle") + 60.0).abs() < 0.01, "the release may carry the final pointer position");
    }
}

#[trial]
fn a_second_press_drag_keeps_its_intermediate_angles_and_reset_local() {
    for momentary in [false, true] {
        let mut rig = Rig::new(momentary, 40.0);
        let origin = rig.at(0.0);
        rig.press();
        rig.fixture.frame(vec![pointer::release(origin)]);
        rig.events.borrow_mut().clear();
        // The next press is close enough in time and position to take the reset route.
        rig.fixture.frame_held(vec![pointer::press(origin)]);
        let at = rig.at(-30.0);
        rig.fixture.frame(vec![pointer::moved(at)]);
        let dragged = rig.view.get().expect("the second press's dragged view").rotation;
        let shared_during_drag = rig.angle.get();
        assert!((dragged - 40.0).abs() > 1.0, "the held second press really rotates the initiating view");
        rig.fixture.frame(vec![pointer::release(at)]);
        assert_eq!(rig.view.get().expect("the double-press reset").rotation, 0.0);
        assert_eq!(rig.events.borrow().last().and_then(|reply| reply.gesture), Some(GesturePhase::Commit));
        assert_eq!(shared_during_drag, None, "the local reset must not leave other views at an interim drag angle");
        assert!(rig.events.borrow().iter().all(|reply| reply.rotation.is_none()));
    }
}

#[trial]
fn escape_and_direct_angle_edits_report_no_shared_rotation() {
    for momentary in [false, true] {
        let mut rig = Rig::new(momentary, 40.0);
        rig.press();
        let at = rig.at(-30.0);
        rig.fixture.frame(vec![pointer::moved(at)]);
        rig.fixture.key(Key::Escape, Modifiers::NONE);
        assert_eq!(rig.angle.get(), None, "the app uses the cancellation outcome to restore secondary views");
        rig.fixture.key(Key::Escape, Modifiers::NONE);
        assert_eq!(rig.angle.get(), None, "the idle Escape reset stays local");
        let mut view = rig.view.get().expect("the canvas view");
        view.rotation = 17.0;
        rig.view.set(Some(view));
        rig.fixture.frame(Vec::new());
        assert_eq!(rig.angle.get(), None, "a direct field edit stays local");
    }
}

#[trial]
fn cancelling_an_active_rotation_restores_its_start_and_reports_one_terminal_outcome() {
    for momentary in [false, true] {
        let mut rig = Rig::new(momentary, 40.0);
        rig.press();
        let at = rig.at(-30.0);
        rig.fixture.frame(vec![pointer::moved(at)]);
        assert!((rig.view.get().expect("the dragged view").rotation - 40.0).abs() > 1.0);
        rig.fixture.key(Key::Escape, Modifiers::NONE);
        assert!((rig.view.get().expect("the restored view").rotation - 40.0).abs() < 0.01);
        {
            let events = rig.events.borrow();
            assert_eq!(events.first().and_then(|reply| reply.gesture), Some(GesturePhase::Begin));
            let terminal = events.last().expect("the cancellation outcome");
            assert_eq!(terminal.gesture, Some(GesturePhase::Cancel));
            assert!(terminal.cancelled);
            assert_eq!(terminal.rotation, None, "rollback must not broadcast the initiating view's angle");
        }
        rig.fixture.frame(vec![pointer::release(at)]);
        assert_eq!(rig.events.borrow().iter().filter(|reply| reply.gesture == Some(GesturePhase::Cancel)).count(), 1);
        assert!(!rig.events.borrow().iter().any(|reply| reply.gesture == Some(GesturePhase::Commit)));
        let count = rig.events.borrow().len();
        rig.fixture.key(Key::Escape, Modifiers::NONE);
        assert_eq!(rig.view.get().expect("the idle reset").rotation, 0.0);
        assert_eq!(rig.events.borrow().len(), count, "idle Escape has no shared gesture outcome");
    }
}

/// Produces the two callbacks' requests at the merge boundary without depending on Escape routing in the fixture.
struct SharedThenLocal;

impl CanvasTool for SharedThenLocal {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        if let Some(space) = cx.space() {
            cx.rotate_view(space.view.rotation(30.0));
        }
    }

    fn hover(&mut self, _: &ToolPointer, cx: &mut ToolContext<'_>) {
        if let Some(space) = cx.space() {
            cx.set_view(space.view.rotation(0.0));
        }
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Ignored
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}
    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}
    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}
    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        NoTool.command_form()
    }
}

#[trial]
fn a_later_local_callback_supersedes_the_shared_drag_angle() {
    let reply = Rc::new(RefCell::new(None));
    let shown_reply = Rc::clone(&reply);
    let mut tool = SharedThenLocal;
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(1500.0, 1000.0), 0.25);
        Canvas::new("Document").document(Size::new(3000.0, 2000.0)).view(view).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                *shown_reply.borrow_mut() = Some(ToolHost::new().run(ui, &pass, &mut tool));
            }
        });
    });
    fixture.settle();
    let center = reply.borrow().as_ref().and_then(|reply| reply.view).expect("the tool's view").rect.center();
    fixture.frame(vec![pointer::moved(center)]);
    let reply = reply.borrow();
    let reply = reply.as_ref().expect("the host response");
    assert_eq!(reply.view.expect("the later local view").rotation, 0.0);
    assert_eq!(reply.rotation, None, "a local view callback must supersede earlier shared rotation metadata");
}
