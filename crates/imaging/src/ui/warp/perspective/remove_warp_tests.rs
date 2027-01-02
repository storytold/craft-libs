use super::super::Plane;
use super::{PerspectiveBar, PerspectiveEdit, PerspectiveSession, PlaneMode};
use craft_ui::testing::{Fixture, trial};
use kurbo::{Point, Rect};
use std::cell::RefCell;
use std::rc::Rc;

#[trial]
fn remove_warp_keeps_the_planes_and_undo_restores_their_targets() {
    let mut session = PerspectiveSession::new(Rect::new(0., 0., 640., 480.));
    let planes = [10., 200.].map(|x| {
        let mut plane = Plane::identity([Point::new(x, 20.), Point::new(x + 100., 20.), Point::new(x + 100., 120.), Point::new(x, 120.)]);
        plane.target[2].y -= 25.;
        plane
    });
    session.replace(planes.to_vec());
    session.apply(PerspectiveEdit::Mode(PlaneMode::Warp));
    let state = Rc::new(RefCell::new(session));
    let bar = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let mut session = bar.borrow_mut();
        for edit in PerspectiveBar::new(&session).show(ui).edits {
            session.apply(edit);
        }
    });
    fixture.room(egui::vec2(1400., 240.)).settle();
    let reset = fixture.by_label("Remove Warp").unwrap();
    fixture.click(&reset).settle();
    let mut session = state.borrow_mut();
    assert_eq!(session.mode(), PlaneMode::Warp);
    assert_eq!(session.planes(), &planes.map(|p| Plane::identity(p.source)));
    assert!(session.undo());
    assert_eq!(session.planes(), &planes);
}
