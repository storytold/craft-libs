//! The host's tooltip over the empty part of a layer row (`LayerTree::row_tip`, photocraft#32059).

use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::{LayersEvent, LayersPanel};
use craft_layers::ui::tree::{LayerInfo, LayerKind};
use craft_ui::contract::Tracked;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::runtime::env::Direction;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// The panel's room: wide enough for a row's parts and inside the 800 by 600 screen of a fixture.
const PANEL: Vec2 = Vec2::new(420.0, 560.0);

/// Rests the pointer at `at` for the tooltip's delay; the host's tooltips that show then.
fn tips_at(fixture: &mut Fixture, at: Pos2) -> Vec<String> {
    fixture.frame(vec![moved(at)]);
    fixture.advance(DELAY);
    fixture.settle();
    fixture.texts().iter().filter(|run| run.text.starts_with("About ")).map(|run| run.text.clone()).collect()
}

/// A rest right of the name shows the hovered row's own tooltip, on a selected and an unselected row and on a group; a
/// rest on the name shows none, and a press where the tooltip shows is still the row's.
#[trial]
fn the_empty_part_of_a_row_shows_that_rows_tooltip_and_stays_the_rows() {
    let mut tree = FakeLayers::default();
    let group = tree.add(None, LayerInfo::new("Group", LayerKind::Group), false);
    tree.add(None, LayerInfo::new("Red", LayerKind::Pixel), false);
    tree.selection.layers = vec![group];
    tree.selection.active = Some(group);
    tree.row_tip = Some(String::from("About {name}"));
    let tree = Tracked::new(tree);
    let events: Rc<RefCell<Vec<LayersEvent<u32>>>> = Rc::default();
    let seen = Rc::clone(&events);
    let mut fixture = Fixture::new(move |ui| seen.borrow_mut().extend(LayersPanel::new(&tree).show(ui).events));
    fixture.room(PANEL);
    fixture.settle();

    let mut empty = Pos2::ZERO;
    for name in ["Group", "Red"] {
        let row = fixture.by_label(name).expect("the layer's row").rect;
        let text = fixture.texts().iter().find(|run| run.text == name).expect("the name is painted").rect;
        empty = Pos2::new((text.right() + row.right()) / 2.0, row.center().y);
        assert_eq!(tips_at(&mut fixture, empty), [format!("About {name}")], "right of {name}");
        assert!(tips_at(&mut fixture, text.center()).is_empty(), "on the name {name}");
    }
    // The click goes to the unselected last row, so a selection event shows that the press stayed the row's.
    fixture.click_at(empty).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, LayersEvent::Select(_))), "a click right of the name selects the row");
}

/// An artboard without masks heads its layers, with its detail at the far end of the name's line: the tooltip shows
/// between the two and not over the detail, in either direction.
#[trial]
fn a_headings_tooltip_shows_between_its_name_and_its_detail() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut tree = FakeLayers::default();
        let mut board = LayerInfo::new("Board", LayerKind::Artboard);
        board.detail = Some(String::from("1080 x 1920"));
        tree.add(None, board, false);
        tree.row_tip = Some(String::from("About {name}"));
        let tree = Tracked::new(tree);
        let mut fixture = Fixture::new(move |ui| {
            let _ = LayersPanel::new(&tree).show(ui);
        });
        fixture.direction(direction).room(PANEL);
        fixture.settle();

        let row = fixture.by_label("Board").expect("the artboard's row").rect;
        let painted = |text: &str| fixture.texts().iter().find(|run| run.text == text).expect("the text is painted").rect;
        let (name, detail) = (painted("Board"), painted("1080 x 1920"));
        let between = if direction == Direction::Rtl { (detail.right() + name.left()) / 2.0 } else { (name.right() + detail.left()) / 2.0 };
        assert_eq!(tips_at(&mut fixture, Pos2::new(between, row.center().y)), ["About Board"], "between the two, {direction:?}");
        assert!(tips_at(&mut fixture, Pos2::new(detail.center().x, row.center().y)).is_empty(), "on the detail, {direction:?}");
    }
}
