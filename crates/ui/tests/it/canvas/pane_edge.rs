//! A docked pane beside a canvas resizes from its inner edge: the grip, not the canvas, takes a press on the edge
//! the two share.

use craft_ui::canvas::Canvas;
use craft_ui::contract::{BodyCx, PaneEdge, ShowContainer as _};
use craft_ui::patterns::dock::{PaneArea, PaneContent, PaneRequest, PaneSpec, PaneState};
use craft_ui::testing::{Fixture, trial};
use egui::{Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct Panes {
    state: Rc<Cell<PaneState>>,
}

impl PaneContent<u32> for Panes {
    fn spec(&self, pane: &u32) -> PaneSpec {
        let label = if *pane == 0 { "Comments" } else { "Notes" };
        PaneSpec::new(label, self.state.get(), Vec2::new(240.0, 120.0))
    }

    fn state(&self, _: &u32) -> Option<PaneState> {
        Some(self.state.get())
    }

    fn body(&mut self, _: &u32, _: &mut Ui, _: &mut BodyCx<'_>) {}
}

/// A press on the shared edge of an end pane and the canvas filling the centre, dragged inward, resizes the pane.
#[trial]
fn a_pane_beside_a_canvas_resizes_from_the_edge_they_share() {
    let state = Rc::new(Cell::new(PaneState::docked(PaneEdge::End, 240.0)));
    let requests = Rc::new(RefCell::new(Vec::new()));
    let (kept, seen) = (state.clone(), requests.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut content = Panes { state: kept.clone() };
        let out = PaneArea::new("Editor", &[0_u32], &mut content).show(ui, |ui, _| {
            // The centre is an area of its own, as an editor keeps its notes pane under the canvas.
            let mut notes = Panes { state: Rc::new(Cell::new(PaneState::docked(PaneEdge::Bottom, 120.0))) };
            let _ = PaneArea::new("Slide", &[1_u32], &mut notes).show(ui, |ui, _| {
                Canvas::new("Document").show(ui, |_, _| ());
            });
        });
        for request in out.requests {
            let mut next = kept.get();
            next.apply(&request);
            kept.set(next);
            seen.borrow_mut().push(request);
        }
    });
    fixture.room(Vec2::new(900.0, 600.0)).settle();
    let pane = fixture.by_label("Comments").expect("the docked pane").rect;
    let canvas = fixture.by_label("Document").expect("the canvas").rect;
    assert!(canvas.right() >= pane.left() - 0.5, "the canvas reaches the pane's edge: {canvas:?} beside {pane:?}");

    fixture.drag_at(pane.left_center(), Vec2::new(-60.0, 0.0)).settle();
    assert!(
        requests.borrow().iter().any(|request| matches!(request, PaneRequest::Resize(0, size) if *size > pane.width())),
        "the edge press resized the pane: {:?}",
        requests.borrow()
    );
}
