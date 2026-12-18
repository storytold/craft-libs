//! `LayersPanel` eye boxes: a hidden layer's box shows an outline (photocraft#20350); an effect row's off box stays
//! empty; and the eye's Alt rule (`EyeAlt`).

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

/// The tooltip a resting pointer shows on the eye of "Shown", over a panel given `tooltip` as its eyes' tooltip.
fn eye_tooltip_shown(tooltip: Option<&'static str>) -> bool {
    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new("Shown", LayerKind::Pixel), false);
    let tree = Tracked::new(tree);
    let mut fixture = Fixture::new(move |ui| {
        let panel = LayersPanel::new(&tree).eye_alt(EyeAlt::Host);
        let panel = match tooltip {
            Some(tooltip) => panel.eye_tooltip(tooltip),
            None => panel,
        };
        let _ = panel.show(ui);
    });
    fixture.room(Vec2::new(420.0, 560.0));
    fixture.settle();
    let eye = fixture.by_label("Visibility Shown").unwrap_or_else(|| panic!("no eye box for Shown")).rect.center();
    fixture.frame(vec![pointer::moved(eye)]).idle(1);
    // Past the tooltip delay
    fixture.advance(1.0).idle(2);
    fixture.by_label(EYE_TIP).is_some()
}

const EYE_TIP: &str = "Alt+click: show only this layer";

/// A host whose Alt clicks on an eye do its own thing (`EyeAlt::Host`) says so in the eye's tooltip (`eye_tooltip`),
/// as TextureCraft's eye said "Alt+click: show only this layer" (texturecraft#1326); a panel given none shows none.
#[trial]
fn an_eye_shows_the_hosts_tooltip_on_hover() {
    assert!(eye_tooltip_shown(Some(EYE_TIP)), "the host's eye tooltip shows on a resting pointer");
    assert!(!eye_tooltip_shown(None), "no eye tooltip without one");
}

/// The text of the tooltip a resting pointer shows on the eye of "Shown", over a panel that gives its eyes
/// `EYE_TIP` and a visibility key.
fn eye_tooltip_with_key() -> Option<String> {
    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new("Shown", LayerKind::Pixel), false);
    let tree = Tracked::new(tree);
    let key = craft_keymap::Chord::new(craft_keymap::Mods::CMD, craft_keymap::Key::Comma);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayersPanel::new(&tree).eye_alt(EyeAlt::Host).visibility_key(key).eye_tooltip(EYE_TIP).show(ui);
    });
    fixture.room(Vec2::new(420.0, 560.0));
    fixture.settle();
    let eye = fixture.by_label("Visibility Shown").unwrap_or_else(|| panic!("no eye box for Shown")).rect.center();
    fixture.frame(vec![pointer::moved(eye)]).idle(1);
    // Past the tooltip delay
    fixture.advance(1.0).idle(2);
    let tree = fixture.tree();
    tree.keys().into_iter().filter_map(|key| tree.name_of(key)).find(|name| name.contains(EYE_TIP)).map(str::to_owned)
}

/// With a visibility key, the key's chord joins the eye's own action in its tooltip, apart from the host's Alt-click
/// hint, which the key does not do.
#[trial]
fn an_eye_tooltip_keeps_the_visibility_key_apart_from_the_hosts_hint() {
    let tip = eye_tooltip_with_key().unwrap_or_else(|| panic!("the host's eye tooltip shows on a resting pointer"));
    // The tooltip's node joins its lines into one name.
    let (own, hint) = tip.split_once(EYE_TIP).unwrap_or_else(|| panic!("the host's hint is in the tooltip: {tip:?}"));
    assert!(hint.trim().is_empty(), "nothing, the chord least of all, follows the host's hint: {tip:?}");
    let own = own.trim();
    assert!(
        own.starts_with("Visibility Shown") && own.len() > "Visibility Shown".len(),
        "the eye's own action, before the hint, carries the chord: {tip:?}"
    );
}
