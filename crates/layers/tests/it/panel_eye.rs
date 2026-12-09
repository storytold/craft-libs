<<<<<<< HEAD
//! `LayersPanel` eye boxes: a hidden layer's box stays empty, also under the pointer (photocraft#16321), and the
//! eye's Alt rule (`EyeAlt`).

use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::{EyeAlt, LayerColumn, LayersEvent, LayersPanel};
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerRowKey};
use craft_ui::contract::Tracked;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Modifiers, Rect, Vec2};
=======
//! `LayersPanel` eye boxes: a hidden layer's box shows an empty square and no icon, also under the pointer
//! (photocraft#16321, #20350); an effect row's off box stays empty.

use craft_layers::ui::mock::{FakeLayers, effects};
use craft_layers::ui::panel::LayersPanel;
use craft_layers::ui::tree::{LayerInfo, LayerKind};
use craft_ui::contract::Tracked;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Rect, Shape, Vec2};
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
use std::cell::RefCell;
use std::rc::Rc;

/// A visible layer over a hidden one, and a layer with its effects open and its "Stroke" effect off.
fn rig() -> Fixture {
    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new("Shown", LayerKind::Pixel), false);
    let mut hidden = LayerInfo::new("Hidden", LayerKind::Pixel);
    hidden.visible = false;
    tree.add(None, hidden, false);
    let mut styled = LayerInfo::new("Styled", LayerKind::Pixel);
    styled.has_effects = true;
    let styled = tree.add(None, styled, false);
    let mut rows = effects(&["Stroke"]);
    rows.items[0].on = false;
    tree.layer_mut(styled).effects = Some(rows);
    tree.layer_mut(styled).effects_open = true;
    let tree = Rc::new(RefCell::new(Tracked::new(tree)));
    let mut fixture = Fixture::new(move |ui| {
        let tree = tree.borrow();
        let _ = LayersPanel::new(&tree).show(ui);
    });
    fixture.room(Vec2::new(420.0, 560.0));
    fixture.settle();
    fixture
}

/// What the frame paints wholly inside the eye box `cell`: (icons, other shapes such as the box).
fn drawn_in(fixture: &mut Fixture, cell: Rect) -> (usize, usize) {
    fn walk(shape: &Shape, cell: Rect, out: &mut (usize, usize)) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, cell, out)),
            shape if !cell.contains_rect(shape.visual_bounding_rect()) => {}
            Shape::Mesh(_) => out.0 += 1,
            _ => out.1 += 1,
        }
    }
    let mut out = (0, 0);
    for shape in fixture.frame_shapes() {
        walk(&shape, cell, &mut out);
    }
    out
}

fn eye(fixture: &Fixture, row: &str) -> Rect {
    fixture.by_label(&format!("Visibility {row}")).unwrap_or_else(|| panic!("no eye box for {row}")).rect
}

/// A visible layer's box draws its eye and no square; a hidden layer's box draws the empty square and no icon, at
/// rest and under the pointer (no crossed-out eye).
#[trial]
fn a_hidden_layers_eye_box_shows_an_empty_square_also_under_the_pointer() {
    let mut fixture = rig();
    let shown = eye(&fixture, "Shown");
    let hidden = eye(&fixture, "Hidden");

    fixture.frame(vec![pointer::moved(shown.center())]).idle(2);
    let (icons, boxes) = drawn_in(&mut fixture, shown);
    assert!(icons > 0, "the visible layer's eye is drawn");
    assert_eq!(boxes, 0, "a visible layer's eye box looks as before: no square");

    let (icons, boxes) = drawn_in(&mut fixture, hidden);
    assert_eq!(icons, 0, "the hidden layer's box holds no icon");
    assert!(boxes > 0, "the hidden layer's box shows its square");

    fixture.frame(vec![pointer::moved(hidden.center())]).idle(2);
    let (icons, boxes) = drawn_in(&mut fixture, hidden);
    assert_eq!(icons, 0, "the hidden layer's box stays empty under the pointer");
    assert!(boxes > 0, "the square stays under the pointer");
}

/// An effect row's off box keeps today's look: nothing drawn at rest (not measured, photocraft#20350).
#[trial]
fn an_effect_rows_off_box_stays_empty() {
    let mut fixture = rig();
    let stroke = eye(&fixture, "Stroke");
    assert_eq!(drawn_in(&mut fixture, stroke), (0, 0), "no icon and no square on an effect row");
}

/// What an eye click with each of `held` reported, one list per click, over a panel with the eye's Alt rule `alt`.
fn eye_clicks(alt: EyeAlt, held: &[Modifiers]) -> Vec<Vec<LayersEvent<u32>>> {
    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new("Shown", LayerKind::Pixel), false);
    tree.add(None, LayerInfo::new("Other", LayerKind::Pixel), false);
    let tree = Tracked::new(tree);
    let seen: Rc<RefCell<Vec<LayersEvent<u32>>>> = Rc::default();
    let sink = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let out = LayersPanel::new(&tree).eye_alt(alt).show(ui);
        sink.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(420.0, 560.0));
    fixture.settle();
    let eye = fixture.by_label("Visibility Shown").unwrap_or_else(|| panic!("no eye box for Shown")).rect.center();
    let mut clicks = Vec::new();
    for mods in held {
        seen.borrow_mut().clear();
        fixture.hold(*mods);
        fixture.frame(vec![pointer::moved(eye)]).idle(1);
        fixture.click_at(eye).idle(2);
        fixture.hold(Modifiers::NONE);
        // Apart in time, so the next click is no double click.
        fixture.advance(1.0).idle(1);
        clicks.push(std::mem::take(&mut *seen.borrow_mut()));
    }
    clicks
}

/// The modifiers of the eye cell clicks among `events`: Alt and Shift.
fn cell_clicks(events: &[LayersEvent<u32>]) -> Vec<(bool, bool)> {
    events
        .iter()
        .filter_map(|event| match event {
            LayersEvent::CellClick { row: LayerRowKey::Layer(1), column: LayerColumn::Visibility, mods, .. } => Some((mods.alt, mods.shift)),
            _ => None,
        })
        .collect()
}

/// Whether `events` switch an eye or show one layer only.
fn toggles(events: &[LayersEvent<u32>]) -> bool {
    events.iter().any(|event| matches!(event, LayersEvent::Toggle(_) | LayersEvent::ShowOnly(_)))
}

/// With `EyeAlt::Host`, Alt and Alt+Shift on an eye report a cell click with the modifiers held and switch no eye; with
/// the default `EyeAlt::ShowOnly`, Alt on an eye still shows only that layer. On Linux many window managers take
/// Alt+press for moving the window, so the press may never reach the app; the panel reads the modifiers of the
/// framework's press, as production did, and has no other path there.
#[trial]
fn with_eye_alt_host_alt_and_alt_shift_on_an_eye_report_cell_clicks_and_toggle_nothing() {
    let host = eye_clicks(EyeAlt::Host, &[Modifiers::ALT, Modifiers::ALT | Modifiers::SHIFT]);
    assert_eq!(cell_clicks(&host[0]), [(true, false)], "Alt is the host's: {:?}", host[0]);
    assert_eq!(cell_clicks(&host[1]), [(true, true)], "Alt+Shift is the host's: {:?}", host[1]);
    assert!(!host.iter().any(|events| toggles(events)), "no eye switches: {host:?}");

    let own = eye_clicks(EyeAlt::ShowOnly, &[Modifiers::ALT]);
    assert!(
        own[0].iter().any(|event| matches!(event, LayersEvent::ShowOnly(LayerRowKey::Layer(1)))),
        "by default Alt shows only that layer: {:?}",
        own[0]
    );
    assert!(cell_clicks(&own[0]).is_empty(), "and reports no cell click: {:?}", own[0]);
}
