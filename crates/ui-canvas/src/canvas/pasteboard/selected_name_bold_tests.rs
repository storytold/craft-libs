//! The active artboard's name is semibold, the other boards' names regular (photocraft#25454), and a name's click area
//! and cut follow the text as drawn.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Rect};
use craft_ui::canvas::{Canvas, PageFrame, Pasteboard};
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::fonts::{SEMIBOLD, deflated_default_definitions, load};
use craft_ui::testing::{Fixture, trial};
use egui::{FontFamily, Pos2, Shape, vec2};
use std::cell::Cell;
use std::rc::Rc;

const FIRST: &str = "Mobile homepage 1";
const SECOND: &str = "Mobile homepage 2";
const BOARD_WIDTH: f64 = 200.0;

/// Two artboards at `zoom`, the one at index `active` active if any, and the index of the last name clicked.
fn boards(active: Option<usize>, zoom: f64) -> (Fixture, Rc<Cell<Option<usize>>>) {
    let board = |at: usize, name: &str| {
        let x = 300.0 * at as f64;
        PageFrame::new(Rect::new(x, 0.0, x + BOARD_WIDTH, 120.0)).name(name).active(active == Some(at))
    };
    let pages = [board(0, FIRST), board(1, SECOND)];
    let clicked = Rc::new(Cell::new(None));
    let seen = Rc::clone(&clicked);
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(250.0, 60.0), zoom);
        let shown = Canvas::new("Document").view(view).show(ui, |ui, body| Pasteboard::new("Pasteboard", &pages).show_at(ui, body.rect));
        if let Some((at, _)) = shown.inner.and_then(|out| out.name_clicked) {
            seen.set(Some(at));
        }
    });
    // Loaded as an app loads them, so the semibold family is used.
    load(fixture.ctx(), deflated_default_definitions());
    fixture.room(vec2(700.0, 300.0)).settle();
    (fixture, clicked)
}

/// Whether each board's name is drawn in the semibold face.
fn bold(fixture: &mut Fixture) -> [bool; 2] {
    let shapes = fixture.frame_shapes();
    [FIRST, SECOND].map(|name| {
        let mut runs = shapes.iter().filter_map(|shape| match shape {
            Shape::Text(text) if text.galley.job.text == name => Some(&text.galley.job.sections),
            _ => None,
        });
        let sections = runs.next().expect("the board's name is drawn");
        sections.iter().all(|section| section.format.font_id.family == FontFamily::Name(SEMIBOLD.into()))
    })
}

/// Where the name `name` is drawn, and whether it is cut.
fn drawn(fixture: &Fixture, name: &str) -> (egui::Rect, bool) {
    let text = fixture.texts().iter().find(|text| text.text == name).expect("the board's name is drawn");
    (text.rect, text.elided)
}

#[trial]
fn only_the_active_boards_name_is_bold() {
    for (active, expected) in [(Some(0), [true, false]), (Some(1), [false, true]), (None, [false, false])] {
        assert_eq!(bold(&mut boards(active, 1.0).0), expected, "active board: {active:?}");
    }
}

#[trial]
fn a_click_at_the_end_of_the_bold_name_picks_its_board() {
    let regular = drawn(&boards(None, 1.0).0, FIRST).0;
    let (mut fixture, clicked) = boards(Some(0), 1.0);
    let (name, cut) = drawn(&fixture, FIRST);
    assert!(!cut && name.right() > regular.right() + 1.0, "the bold name {name:?} ends past the regular one {regular:?}");
    let part = fixture.by_label(FIRST).expect("the name's part").rect;
    assert!((part.right() - name.right()).abs() < 1.0, "the click area {part:?} ends with the name as drawn {name:?}");
    fixture.click_at(Pos2::new(name.right() - 0.5, name.center().y)).settle();
    assert_eq!(clicked.get(), Some(0));
}

#[trial]
fn a_bold_name_wider_than_its_board_is_cut_inside_the_board() {
    let zoom = 0.35;
    let (name, cut) = drawn(&boards(Some(0), zoom).0, FIRST);
    assert!(cut, "the name is cut: {name:?}");
    assert!(name.width() <= (BOARD_WIDTH * zoom) as f32, "the cut name {name:?} stays inside its board's width");
}
