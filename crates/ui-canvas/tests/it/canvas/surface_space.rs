//! A canvas without a view (vp.C1): its body and its tool read a space whose document units are the canvas's screen
//! points, the wheel goes to the tool and moves no view, a middle press is a tool press, and a region the tool claims
//! is hit where its points lie on screen.

use craft_behavior::kurbo::{Point, Rect as DocRect};
use craft_behavior::{CancelReason, PointerButton};
use craft_keymap::Mods;
use craft_ui::canvas::{
    CanvasSpace, CanvasTool, CanvasWords, CropOverlay, ToolAction, ToolContext, ToolPath, ToolPointer, ToolRegion, canvas_space,
};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::primitives::Draw;
use craft_ui::testing::{ToolFixture, pointer, trial};
use egui::{Pos2, Rect, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// Half a point: the most a published view may move a point when it aligns to device pixels.
const NEAR: f64 = 0.5;

/// A press the tool saw: its button, its screen point, and that point in the tool's space's document units.
#[derive(Clone, Copy, Debug)]
struct Pressed {
    button: PointerButton,
    at: Pos2,
    doc: Option<Point>,
}

/// A tool that takes the primary and middle buttons and the wheel, and records what reached it.
#[derive(Default)]
struct Surface {
    regions: Vec<ToolRegion>,
    presses: Vec<Pressed>,
    wheels: usize,
}

impl CanvasTool for Surface {
    fn regions(&self) -> Vec<ToolRegion> {
        self.regions.clone()
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        let doc = cx.space().map(|space| space.view.to_doc(pointer.pos));
        self.presses.push(Pressed { button: pointer.button, at: pointer.pos, doc });
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn wheel(&mut self, _: &craft_behavior::Wheel, _: Pos2, _: &mut ToolContext<'_>) -> bool {
        self.wheels += 1;
        true
    }

    fn takes(&self, button: PointerButton, _: Mods) -> bool {
        matches!(button, PointerButton::Primary | PointerButton::Middle)
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("a surface trial's tool")
    }
}

fn near(a: Point, b: Point) -> bool {
    a.distance(b) <= NEAR
}

fn doc(at: Pos2) -> Point {
    Point::new(f64::from(at.x), f64::from(at.y))
}

#[trial]
fn a_canvas_without_a_view_publishes_its_screen_space_and_leaves_the_wheel_to_the_tool() {
    let start = DocRect::new(20.0, 20.0, 100.0, 80.0);
    let crop = Rc::new(RefCell::new(craft_behavior::geometry::CropBox::upright(start)));
    let space = Rc::new(RefCell::new(None::<CanvasSpace>));
    let (shown, seen) = (Rc::clone(&crop), Rc::clone(&space));
    let mut fixture = ToolFixture::with_body("Surface", Surface::default(), move |ui, body| {
        if let Some(published) = canvas_space(&body.env) {
            *seen.borrow_mut() = Some(published);
        }
        let room = Rect::from_min_size(body.rect.min, Vec2::new(160.0, 120.0));
        let _ = CropOverlay::new("Crop", Bind::bound(&mut *shown.borrow_mut())).show_at(ui, room);
    });
    fixture.fixture().idle(2);

    // The body reads a space that maps a screen point to itself, with the picture slot.
    let published = space.borrow().expect("a canvas without a view publishes a space to its body");
    let canvas = fixture.canvas().rect;
    let centre = canvas.center();
    assert!(near(published.view.to_doc(centre), doc(centre)), "the space maps a screen point to itself: {:?}", published.view);
    assert!(near(published.view.to_doc(canvas.min), doc(canvas.min)), "also away from the centre: {:?}", published.view);
    assert!(published.picture_slot().is_some(), "the space carries the canvas's picture slot");

    // A wheel over the canvas reaches the tool and moves no view.
    let away = canvas.right_bottom() - Vec2::splat(30.0);
    fixture.fixture().frame(vec![pointer::moved(away)]);
    fixture.fixture().frame(vec![pointer::wheel_lines(-1.0)]).idle(2);
    assert!(fixture.tool().wheels > 0, "the wheel reaches the tool");
    let after = space.borrow().expect("the space stays published");
    assert_eq!(after.view, published.view, "the wheel moves no view");

    // A primary press away from the controls reaches the tool with the point in the same units.
    fixture.press_at(away).release_at(away);
    let primary = *fixture.tool().presses.last().expect("the press reaches the tool");
    assert_eq!(primary.button, PointerButton::Primary);
    let pressed = primary.doc.expect("the tool reads the space too");
    assert!(near(pressed, doc(primary.at)), "the tool's space maps its press to the same point: {pressed:?} at {:?}", primary.at);

    // A middle press is a tool press: there is no view to pan.
    fixture.middle_drag_from(away, Vec2::new(-20.0, -10.0));
    let middle = fixture.tool().presses.iter().filter(|press| press.button == PointerButton::Middle).count();
    assert_eq!(middle, 1, "the middle press reaches the tool: {:?}", fixture.tool().presses);

    // A region given in document units, which are screen points here, takes a press over the crop's corner there.
    let words = CanvasWords::default();
    let corner = fixture.fixture().by_label(words.crop_top_left.as_str()).expect("the crop shows its corners").rect.center();
    let around = |by: f64| {
        let c = doc(corner);
        vec![Point::new(c.x - by, c.y - by), Point::new(c.x + by, c.y - by), Point::new(c.x + by, c.y + by), Point::new(c.x - by, c.y + by)]
    };
    fixture.tool_mut().regions = vec![ToolRegion::polygon(around(12.0))];
    fixture.fixture().idle(1);
    let before = fixture.tool().presses.len();
    let by = Vec2::new(20.0, 15.0);
    fixture.press_at(corner).move_to(corner + by * 0.5).move_to(corner + by).release_at(corner + by);
    assert_eq!(fixture.tool().presses.len(), before + 1, "the press in the region is the tool's");
    assert_eq!(crop.borrow().rect, start, "the corner under the region does not move");
}
