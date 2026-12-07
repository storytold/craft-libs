//! `ToolHost::hand_over_press` (vp.C7b): a canvas control's held press goes on as the selected tool's drag.

use craft_behavior::CancelReason;
use craft_behavior::kurbo::Rect as DocRect;
use craft_ui::canvas::{CanvasTool, CanvasWords, CropOverlay, ToolAction, ToolContext, ToolHost, ToolPath, ToolPointer};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::primitives::Draw;
use craft_ui::testing::{ToolFixture, trial};
use egui::{Id, Pos2, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Call {
    Press(Pos2),
    Drag,
    Release,
    Cancel(CancelReason),
}

/// A tool that claims every press and records what the host called.
#[derive(Default)]
struct Recorder {
    calls: Vec<Call>,
}

impl CanvasTool for Recorder {
    fn press(&mut self, pointer: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        self.calls.push(Call::Press(pointer.pos));
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {
        self.calls.push(Call::Drag);
    }

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {
        self.calls.push(Call::Release);
    }

    fn cancel(&mut self, reason: CancelReason, _: &mut ToolContext<'_>) {
        self.calls.push(Call::Cancel(reason));
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("a handover trial's tool")
    }
}

#[trial]
fn a_press_handed_to_the_canvas_continues_as_the_selected_tools_drag() {
    let start = DocRect::new(20.0, 20.0, 100.0, 80.0);
    let crop = Rc::new(RefCell::new(craft_behavior::geometry::CropBox::upright(start)));
    // The canvas's id, and the origin the next pass hands the held press over from: sent once, by the first pass
    // after the test asks.
    let canvas = Rc::new(Cell::new(Id::NULL));
    let hand = Rc::new(Cell::new(None::<Pos2>));
    let (shown, id, asked) = (Rc::clone(&crop), Rc::clone(&canvas), Rc::clone(&hand));
    let mut fixture = ToolFixture::with_body("Handover", Recorder::default(), move |ui, body| {
        if let Some(origin) = asked.take() {
            ToolHost::hand_over_press(ui.ctx(), id.get(), origin);
        }
        let room = Rect::from_min_size(body.rect.min, Vec2::new(160.0, 120.0));
        let _ = CropOverlay::new("Crop", Bind::bound(&mut *shown.borrow_mut())).show_at(ui, room);
    });
    canvas.set(fixture.canvas_id());
    let in_gesture = |fixture: &mut ToolFixture<Recorder>| ToolHost::in_gesture(fixture.fixture().ctx(), canvas.get());
    let pressing = |fixture: &mut ToolFixture<Recorder>| ToolHost::controls_pressing(fixture.fixture().ctx(), canvas.get());

    // With no press held, a handover does nothing.
    let away = fixture.canvas().rect.right_bottom() - Vec2::splat(30.0);
    hand.set(Some(away));
    fixture.move_to(away).fixture().idle(2);
    assert!(fixture.tool().calls.is_empty(), "no press, nothing handed over: {:?}", fixture.tool().calls);
    assert!(!in_gesture(&mut fixture), "the tool runs no gesture");

    // A corner drag of the crop is the control's press.
    let words = CanvasWords::default();
    let corner = fixture.fixture().by_label(words.crop_top_left.as_str()).expect("the crop shows its corners").rect.center();
    let step = Vec2::new(10.0, 6.0);
    fixture.press_at(corner).move_to(corner + step).move_to(corner + step * 2.0);
    assert!(pressing(&mut fixture), "the corner drag is the control's gesture");
    assert!(fixture.tool().calls.is_empty(), "the control's press is not the tool's");

    // Handed over: the control's gesture ends, and the tool's press starts at the origin given.
    let origin = corner + step * 2.0;
    hand.set(Some(origin));
    fixture.move_to(corner + step * 3.0);
    let handed = crop.borrow().rect;
    fixture.move_to(corner + step * 4.0).move_to(corner + step * 5.0);
    let (diag_pressing, diag_gesture) = (pressing(&mut fixture), in_gesture(&mut fixture));
    let diag_calls = fixture.tool().calls.clone();
    let diag_moved = crop.borrow().rect != handed;
    eprintln!(
        "DIAG a_press_handed_to_the_canvas_continues_as_the_selected_tools_drag: pressing={diag_pressing} in_gesture={diag_gesture} calls={diag_calls:?} crop_moved={diag_moved}"
    );
    assert!(!pressing(&mut fixture), "the control holds no press after the handover");
    assert!(in_gesture(&mut fixture), "the tool holds the press");
    fixture.release_at(corner + step * 5.0);

    let calls = fixture.tool().calls.clone();
    assert_eq!(calls.first(), Some(&Call::Press(origin)), "the tool's press starts at the origin: {calls:?}");
    assert_eq!(calls.iter().filter(|call| matches!(call, Call::Press(_))).count(), 1, "one press: {calls:?}");
    assert!(calls.contains(&Call::Drag), "the later moves are the tool's drag: {calls:?}");
    assert_eq!(calls.last(), Some(&Call::Release), "the release ends the tool's gesture: {calls:?}");
    assert!(!calls.iter().any(|call| matches!(call, Call::Cancel(_))), "nothing cancels the handed press: {calls:?}");
    assert_eq!(crop.borrow().rect, handed, "the moves after the handover leave the crop where the handover left it");
    assert!(!in_gesture(&mut fixture), "the release ends the gesture");
}
