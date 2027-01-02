//! Text tabs under `TextTabLook::Accent`: the underline takes another colour than the plain look's (and the strong
//! look's keeps the plain one), and selecting a tab leaves every tab where it was, though the selected label is heavier.
//! Under `TextTabHeight` the tabs stand taller, with the underline on their bottom edge.

use craft_behavior::keyed;
use craft_ui::contract::ShowCollection as _;
use craft_ui::tabs::{Tab, TabKind, TabStrip, TextTabHeight, TextTabLook};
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

/// The shown tab's rect, its label's and its detail's, and the underline's ends, for text tabs of `height`.
fn detailed_tab(height: TextTabHeight) -> (Rect, Rect, Rect, [egui::Pos2; 2]) {
    let mut fixture = Fixture::new(move |ui| {
        let source = keyed(&[0_usize, 1], |key: &usize| *key);
        let tab = |key: &usize| Tab::new(MODES[*key]).detail("12");
        let _ = TabStrip::new("Modes").kind(TabKind::Text).shown(0).show_items(ui, &source, &mut |key, _| tab(key));
    });
    fixture.root_value(height);
    fixture.room(egui::vec2(480.0, 80.0)).settle();
    let tab = fixture.by_role(craft_ui::contract::Role::TAB).first().expect("a tab").rect;
    let run = |text: &str| fixture.texts().iter().find(|run| run.text == text && tab.contains(run.rect.center())).expect("a painted run").rect;
    let (label, detail) = (run(MODES[0]), run("12"));
    let line = fixture.frame_shapes().iter().find_map(|shape| match shape {
        egui::Shape::Path(path) if !path.closed && path.points.len() == 2 => Some([path.points[0], path.points[1]]),
        _ => None,
    });
    (tab, label, detail, line.expect("an underline"))
}

/// Tabs in a row of their own stand taller than their line, with the label in the middle and the underline on the
/// bottom edge under the label and the detail; beside a toolbar they are taller still.
#[trial]
fn a_row_of_text_tabs_underlines_the_label_and_the_detail_on_its_bottom_edge() {
    let (line, ..) = detailed_tab(TextTabHeight::Line);
    let (row, label, detail, [from, to]) = detailed_tab(TextTabHeight::Row);
    let (toolbar, ..) = detailed_tab(TextTabHeight::Toolbar);
    assert!(line.height() < row.height() && row.height() < toolbar.height(), "{line:?} {row:?} {toolbar:?}");
    assert!((label.center().y - row.center().y).abs() <= 1.0, "the label is in the middle: {label:?} in {row:?}");
    assert!(from.x.min(to.x) <= label.left() + 1.0 && from.x.max(to.x) >= detail.right() - 1.0, "{from:?} to {to:?} under {label:?} and {detail:?}");
    assert!(row.bottom() - from.y < from.y - label.bottom(), "the line is at the bottom edge {}: {from:?}", row.bottom());
}

/// The ink each painted run of `text` is drawn in.
fn inks_of(shapes: &[egui::Shape], text: &str) -> Vec<Color32> {
    let mut found = Vec::new();
    let mut stack: Vec<&egui::Shape> = shapes.iter().collect();
    while let Some(shape) = stack.pop() {
        match shape {
            egui::Shape::Text(run) if run.galley.job.text == text => {
                let section = run.galley.job.sections.first().map(|section| section.format.color);
                found.push(run.override_text_color.or(section.filter(|c| *c != Color32::PLACEHOLDER)).unwrap_or(run.fallback_color));
            }
            egui::Shape::Vec(nested) => stack.extend(nested.iter()),
            _ => {}
        }
    }
    found
}

#[trial]
fn faint_text_tabs_dim_the_other_labels_below_the_plain_ones() {
    let mut plain = strip(TextTabLook::Plain, Rc::new(Cell::new(1)));
    let mut faint = strip(TextTabLook::Faint, Rc::new(Cell::new(1)));
    let (plain_shapes, faint_shapes) = (plain.frame_shapes(), faint.frame_shapes());
    let ink = |shapes: &[egui::Shape], name: &str| *inks_of(shapes, name).first().expect("a painted label");
    assert_eq!(ink(&faint_shapes, "Edit"), ink(&plain_shapes, "Edit"), "the shown label keeps the text colour");
    assert_ne!(ink(&faint_shapes, "Read"), ink(&plain_shapes, "Read"), "the other labels take another ink than the plain look's");
    assert_ne!(ink(&faint_shapes, "Read"), ink(&faint_shapes, "Edit"), "and stay apart from the shown one");
    assert_eq!(underline_color(&mut faint), underline_color(&mut plain), "the underline stays in the text colour");
}
