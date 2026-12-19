//! `LayersPanel` eye boxes: a hidden layer's box shows an outline (photocraft#20350); an effect row's off box stays
//! empty; the eye's Alt rule (`EyeAlt`); and the host's eye fill and selected edge (TextureCraft's row marks).

use craft_layers::ui::mock::{FakeLayers, effects};
use craft_layers::ui::panel::{EyeAlt, LayerColumn, LayersEvent, LayersPanel};
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerRowKey};
use craft_theme::{Contrast, Mode};
use craft_ui::contract::Tracked;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Color32, Modifiers, Rect, Shape, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// A visible layer over a hidden one, and a layer with its effects open and its "Stroke" effect off.
fn rig(mode: Mode, contrast: Contrast) -> Fixture {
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
    fixture.room(Vec2::new(420.0, 560.0)).theme(mode, contrast);
    fixture.settle();
    fixture
}

/// Shapes wholly inside the visibility cell, excluding the fill around it, with nested shape lists walked.
fn shapes_in(fixture: &mut Fixture, cell: Rect) -> Vec<Shape> {
    fn walk(shape: Shape, cell: Rect, out: &mut Vec<Shape>) {
        match shape {
            Shape::Vec(shapes) => shapes.into_iter().for_each(|shape| walk(shape, cell, out)),
            shape if cell.contains_rect(shape.visual_bounding_rect()) => out.push(shape),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for shape in fixture.frame_shapes() {
        walk(shape, cell, &mut out);
    }
    out
}

/// What the frame paints wholly inside the eye box `cell`: (icons, other shapes such as the box).
fn drawn_in(fixture: &mut Fixture, cell: Rect) -> (usize, usize) {
    let shapes = shapes_in(fixture, cell);
    let icons = shapes.iter().filter(|shape| matches!(shape, Shape::Mesh(_))).count();
    (icons, shapes.len() - icons)
}

fn assert_empty_outline(fixture: &mut Fixture, cell: Rect) {
    let shapes = shapes_in(fixture, cell);
    let [Shape::Rect(outline)] = shapes.as_slice() else {
        panic!("expected exactly one outlined rectangle, got {shapes:?}");
    };
    assert_eq!(outline.fill, Color32::TRANSPARENT);
    assert!(outline.stroke.width > 0.0);
    assert!(outline.rect.width() > 0.0);
    assert!((outline.rect.width() - outline.rect.height()).abs() < 0.01);
    assert!(outline.rect.width() < cell.width() && outline.rect.height() < cell.height());
}

/// A visible layer's box draws its eye and no square; a hidden layer's box draws the empty outline and no icon, at
/// rest and under the pointer (no crossed-out eye).
#[trial]
fn a_hidden_layers_eye_box_is_an_empty_outline_at_rest_and_hovered() {
    for mode in [Mode::Light, Mode::Dark] {
        for contrast in [Contrast::Standard, Contrast::High] {
            let mut fixture = rig(mode, contrast);
            let shown = fixture.by_label("Visibility Shown").unwrap_or_else(|| panic!("no eye box for Shown")).rect;
            let hidden = fixture.by_label("Visibility Hidden").unwrap_or_else(|| panic!("no eye box for Hidden")).rect;

            assert_empty_outline(&mut fixture, hidden);
            fixture.frame(vec![pointer::moved(shown.center())]).idle(2);
            let (icons, boxes) = drawn_in(&mut fixture, shown);
            assert!(icons > 0, "the visible layer's eye is drawn");
            assert_eq!(boxes, 0, "a visible layer's eye box looks as before: no square");

            let (icons, _) = drawn_in(&mut fixture, hidden);
            assert_eq!(icons, 0, "the hidden layer's box holds no icon");

            fixture.frame(vec![pointer::moved(hidden.center())]).idle(2);
            let (icons, _) = drawn_in(&mut fixture, hidden);
            assert_eq!(icons, 0, "the hidden layer's box stays empty of icons under the pointer");
            assert_empty_outline(&mut fixture, hidden);
        }
    }
}

/// An effect row's off box keeps today's look: nothing drawn at rest (not measured, photocraft#20350).
#[trial]
fn an_effect_rows_off_box_stays_empty() {
    let mut fixture = rig(Mode::Light, Contrast::Standard);
    let stroke = fixture.by_label("Visibility Stroke").unwrap_or_else(|| panic!("no eye box for Stroke")).rect;
    assert_eq!(drawn_in(&mut fixture, stroke), (0, 0), "no icon and no outline on an effect row");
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

/// A host mark colour no theme paints by itself.
const MARK: Color32 = Color32::from_rgb(200, 30, 160);

/// Whether any shape wholly inside `cell` is filled with `color`.
fn filled_in(fixture: &mut Fixture, cell: Rect, color: Color32) -> bool {
    shapes_in(fixture, cell).iter().any(|shape| match shape {
        Shape::Rect(rect) => rect.fill == color,
        Shape::Path(path) => path.fill == color,
        _ => false,
    })
}

/// The host's eye fill sits behind a shown layer's eye only: a hidden layer's box keeps its empty outline (#1334)
#[trial]
fn the_hosts_eye_fill_marks_shown_layers_only() {
    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new("Shown", LayerKind::Pixel), false);
    let mut solo = LayerInfo::new("Solo", LayerKind::Pixel);
    solo.soloed = true;
    tree.add(None, solo, false);
    let mut hidden = LayerInfo::new("Hidden", LayerKind::Pixel);
    hidden.visible = false;
    tree.add(None, hidden, false);
    let tree = Tracked::new(tree);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayersPanel::new(&tree).eye_fill(craft_ui::style::DataColor::new(MARK)).show(ui);
    });
    fixture.room(Vec2::new(420.0, 560.0));
    fixture.settle();
    let shown = fixture.by_label("Visibility Shown").unwrap_or_else(|| panic!("no eye box for Shown")).rect;
    let hidden = fixture.by_label("Visibility Hidden").unwrap_or_else(|| panic!("no eye box for Hidden")).rect;

    let solo = fixture.by_label("Visibility Solo").expect("a solo eye").rect;
    assert!(!filled_in(&mut fixture, solo.expand(1.0), MARK), "the host fill would replace the solo eye's warning ink");
    assert!(filled_in(&mut fixture, shown.expand(1.0), MARK), "the shown layer's eye sits on the host's fill");
    assert!(!filled_in(&mut fixture, hidden.expand(1.0), MARK), "the hidden layer's eye has no fill");
    assert_empty_outline(&mut fixture, hidden);
}

/// A pale host fill must not hide the eye, even in a theme whose foreground is light.
#[trial]
fn the_eye_contrasts_with_light_and_dark_host_fills() {
    for fill in [Color32::WHITE, Color32::BLACK] {
        let mut tree = FakeLayers::default();
        tree.add(None, LayerInfo::new("Shown", LayerKind::Pixel), false);
        let tree = Tracked::new(tree);
        let mut fixture = Fixture::new(move |ui| {
            let _ = LayersPanel::new(&tree).eye_fill(craft_ui::style::DataColor::new(fill)).show(ui);
        });
        fixture.room(Vec2::new(420.0, 560.0)).theme(Mode::Light, Contrast::Standard);
        fixture.settle();
        let eye = fixture.by_label("Visibility Shown").expect("a visibility toggle").rect;
        let ink = shapes_in(&mut fixture, eye)
            .into_iter()
            .find_map(|shape| match shape {
                Shape::Mesh(mesh) => mesh.vertices.first().map(|vertex| vertex.color),
                _ => None,
            })
            .expect("a visible eye");
        assert!(craft_theme::contrast_ratio(ink.into(), fill.into()) >= 3.0, "eye {ink:?} against {fill:?}");
    }
}

/// The host's selected edge marks the selected rows and no other (#1334)
#[trial]
fn the_hosts_selected_edge_marks_the_selected_rows_only() {
    use craft_layers::ui::tree::{LayerPart, LayerSelection};
    use craft_ui::contract::Role;

    let mut tree = FakeLayers::default();
    let picked = tree.add(None, LayerInfo::new("Picked", LayerKind::Pixel), false);
    tree.add(None, LayerInfo::new("Other", LayerKind::Pixel), false);
    tree.selection = LayerSelection::new(vec![picked], Some(picked), LayerPart::Pixels);
    let tree = Tracked::new(tree);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayersPanel::new(&tree).selected_edge(craft_ui::style::DataColor::new(MARK)).show(ui);
    });
    fixture.room(Vec2::new(420.0, 560.0));
    fixture.settle();
    // A row is the tree item that holds the layer's eye box
    let row = |fixture: &mut Fixture, name: &str| {
        let eye = fixture.by_label(&format!("Visibility {name}"))?.rect.center();
        fixture.by_role(Role::TREE_ITEM).into_iter().find(|row| row.rect.contains(eye)).map(|row| row.rect)
    };
    let picked = row(&mut fixture, "Picked").expect("the picked row");
    let other = row(&mut fixture, "Other").expect("the other row");

    assert!(filled_in(&mut fixture, picked.expand(1.0), MARK), "the selected row shows the host's edge");
    assert!(!filled_in(&mut fixture, other.expand(1.0), MARK), "a row not selected shows no edge");
}
