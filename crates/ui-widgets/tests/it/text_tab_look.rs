//! Text tabs under `TextTabLook::Accent`: the underline takes another colour than the plain look's (and the strong
//! look's keeps the plain one), and selecting a tab leaves every tab where it was, though the selected label is heavier.

use craft_behavior::keyed;
use craft_ui::contract::ShowCollection as _;
use craft_ui::tabs::{Tab, TabKind, TabStrip, TextTabLook};
use craft_ui::testing::{Fixture, trial};
use egui::epaint::ColorMode;
use egui::{Color32, Rect};
use std::cell::Cell;
use std::rc::Rc;

const MODES: [&str; 3] = ["Read", "Edit", "Convert"];

/// A strip of three text tabs showing the tab in `shown`, under `look`.
fn strip(look: TextTabLook, shown: Rc<Cell<usize>>) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = TabStrip::new("Modes").kind(TabKind::Text).shown(shown.get()).show_items(ui, &source, &mut |key, _| Tab::new(MODES[*key]));
    });
    fixture.root_value(look);
    fixture.room(egui::vec2(480.0, 80.0)).settle();
    fixture
}

fn rects(fixture: &Fixture) -> Vec<Rect> {
    MODES.iter().map(|name| fixture.by_label(name).expect("text tab").rect).collect()
}

/// The colour of the selected tab's underline: the one flat two-point open path the frame paints.
fn underline_color(fixture: &mut Fixture) -> Option<Color32> {
    fixture.frame_shapes().iter().find_map(|shape| match shape {
        egui::Shape::Path(path) if !path.closed && path.points.len() == 2 && (path.points[0].y - path.points[1].y).abs() < 0.01 => {
            match &path.stroke.color {
                ColorMode::Solid(color) => Some(*color),
                _ => None,
            }
        }
        _ => None,
    })
}

#[trial]
fn accent_text_tabs_underline_in_another_colour_than_plain_ones() {
    let plain = underline_color(&mut strip(TextTabLook::Plain, Rc::new(Cell::new(0)))).expect("plain underline");
    let accent = underline_color(&mut strip(TextTabLook::Accent, Rc::new(Cell::new(0)))).expect("accent underline");
    assert_ne!(plain, accent, "the accent look's underline is not the text colour");
    let strong = underline_color(&mut strip(TextTabLook::Strong, Rc::new(Cell::new(0)))).expect("strong underline");
    assert_eq!(strong, plain, "the strong look's underline stays in the text colour, as the plain look's");
}

#[trial]
fn selecting_an_accent_text_tab_leaves_its_neighbours_in_place() {
    let shown = Rc::new(Cell::new(0));
    let mut fixture = strip(TextTabLook::Accent, shown.clone());
    let before = rects(&fixture);
    shown.set(2);
    fixture.settle();
    let after = rects(&fixture);
    for (a, b) in before.iter().zip(&after) {
        assert!((a.left() - b.left()).abs() < 0.5 && (a.width() - b.width()).abs() < 0.5, "the tabs stay put: {before:?} then {after:?}");
    }
}
