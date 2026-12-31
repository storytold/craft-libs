//! The selected Hand's Cmd and Alt drags with Scrubby Zoom off: Cmd draws the zoom rectangle, Alt shows nothing while
//! the pointer moves and steps the zoom out once about the press point on release.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::canvas::{Canvas, HandTool, Momentary, NavigationOptions, ToolHost, tool_pass};
use craft_ui::contract::ShowContainer as _;
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Modifiers, Pos2, Shape, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::tools::options;

/// A canvas with the Hand selected and the momentary set lending the Zoom.
struct Rig {
    fixture: Fixture,
    view: Rc<Cell<Option<CanvasView>>>,
}

/// What a drag showed before its release and the view after it.
struct Dragged {
    press: Pos2,
    before: CanvasView,
    view_held: CanvasView,
    drew: bool,
    read_out: bool,
    after: CanvasView,
}

impl Rig {
    fn new() -> Self {
        Rig::at(1.0)
    }

    /// The view starts at `zoom`.
    fn at(zoom: f64) -> Self {
        let options: NavigationOptions = options(|o| (o.animated_zoom, o.scrubby_zoom) = (false, false));
        let view = Rc::new(Cell::new(None));
        let shown = Rc::clone(&view);
        let hand = RefCell::new(HandTool::new(options));
        let mut set = Momentary::new(options);
        set.hand_selected(true);
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let current = shown.get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), zoom));
            let mut reply = None;
            let canvas = Canvas::new("Document").document(Size::new(1200.0, 900.0)).view(current).show(ui, |ui, body| {
                if let Some(pass) = tool_pass(&body.env) {
                    reply = Some(ToolHost::new().momentary(&mut set).run(ui, &pass, &mut *hand.borrow_mut()));
                }
            });
            shown.set(Some(reply.unwrap_or_default().view.or(canvas.output.view).unwrap_or(current)));
        });
        fixture.settle();
        Rig { fixture, view }
    }

    fn view(&self) -> CanvasView {
        self.view.get().expect("the canvas ran")
    }

    /// How many meshes a frame paints: the dashes of the zoom rectangle are one.
    fn meshes(&mut self) -> usize {
        self.fixture.frame_shapes().iter().filter(|shape| matches!(shape, Shape::Mesh(_))).count()
    }

    /// Drags by `by` with `mods` held at the press only.
    fn drag(mut self, mods: Modifiers, by: Vec2) -> Dragged {
        let press = self.fixture.by_role(Role::CANVAS)[0].rect.center() - Vec2::new(60.0, 40.0);
        self.fixture.hold(mods).frame(vec![pointer::moved(press)]);
        let (before, idle) = (self.view(), self.meshes());
        self.fixture.frame(vec![pointer::press(press)]).frame(vec![pointer::moved(press + by * 0.5)]);
        self.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(press + by)]);
        let read_out = self.fixture.texts().iter().any(|run| run.text.contains(" px"));
        let drew = self.meshes() > idle;
        let view_held = self.view();
        self.fixture.frame(vec![pointer::release(press + by)]).settle();
        Dragged { press, before, view_held, drew, read_out, after: self.view() }
    }
}

#[trial]
fn an_alt_drag_of_the_hand_shows_no_rectangle_and_steps_out_about_the_press_point() {
    // Level and upright drags too: the way the pointer went does not matter.
    for by in [Vec2::new(100.0, 60.0), Vec2::new(-100.0, -60.0), Vec2::new(100.0, 0.0), Vec2::new(0.0, -80.0)] {
        let drag = Rig::new().drag(Modifiers::ALT, by);
        assert_eq!(drag.view_held, drag.before, "{by}: the view stays until the release");
        assert!(!drag.drew && !drag.read_out, "{by}: no rectangle ({}) and no size ({})", drag.drew, drag.read_out);
        assert!(drag.after.zoom < drag.before.zoom, "{by}: the release zooms out");
        let click = Rig::new().drag(Modifiers::ALT, Vec2::ZERO);
        assert_eq!(drag.after.zoom, click.after.zoom, "{by}: by the one step a click takes");
        let moved = (drag.after.to_screen(drag.before.to_doc(drag.press)) - drag.press).length();
        assert!(moved < 0.5, "{by}: the pressed point stays under the press, moved by {moved}");
    }
}

#[trial]
fn an_alt_drag_of_the_hand_below_the_least_zoom_keeps_the_view() {
    for by in [Vec2::new(100.0, 60.0), Vec2::new(100.0, 0.0)] {
        let drag = Rig::at(1e-5).drag(Modifiers::ALT, by);
        assert_eq!(drag.after, drag.before, "{by}: a zoom out never raises the zoom");
    }
}

#[trial]
fn a_command_drag_of_the_hand_shows_the_rectangle_and_zooms_in_to_it() {
    let drag = Rig::new().drag(Modifiers::COMMAND, Vec2::new(100.0, 60.0));
    assert_eq!(drag.view_held, drag.before, "the view stays until the release");
    assert!(drag.drew && drag.read_out, "the rectangle ({}) and its size ({}) show", drag.drew, drag.read_out);
    assert!(drag.after.zoom > drag.before.zoom, "the release zooms in");
}
