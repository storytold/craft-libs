//! `LayersPanel` eye boxes: a hidden layer's box stays empty, also under the pointer (photocraft#16321), and the
//! eye's Alt rule (`EyeAlt`).

use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::{EyeAlt, LayerColumn, LayersEvent, LayersPanel};
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerRowKey};
use craft_ui::contract::Tracked;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Modifiers, Rect, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// A visible layer over a hidden one.
fn rig() -> Fixture {
    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new("Shown", LayerKind::Pixel), false);
    let mut hidden = LayerInfo::new("Hidden", LayerKind::Pixel);
    hidden.visible = false;
    tree.add(None, hidden, false);
    let tree = Rc::new(RefCell::new(Tracked::new(tree)));
    let mut fixture = Fixture::new(move |ui| {
        let tree = tree.borrow();
        let _ = LayersPanel::new(&tree).show(ui);
    });
    fixture.room(Vec2::new(420.0, 560.0));
    fixture.settle();
    fixture
}

/// How many shapes the frame paints wholly inside the eye box `cell`: its icon, not the row's fill around it.
fn drawn_in(fixture: &mut Fixture, cell: Rect) -> usize {
    fixture.frame_shapes().iter().filter(|shape| cell.contains_rect(shape.visual_bounding_rect())).count()
}

/// The pointer over a hidden layer's eye box draws nothing there (no crossed-out eye), while a visible layer's box
/// under the pointer draws its eye.
#[trial]
fn a_hidden_layers_eye_box_stays_empty_under_the_pointer() {
    let mut fixture = rig();
    let shown = fixture.by_label("Visibility Shown").unwrap_or_else(|| panic!("no eye box for Shown")).rect;
    let hidden = fixture.by_label("Visibility Hidden").unwrap_or_else(|| panic!("no eye box for Hidden")).rect;

    fixture.frame(vec![pointer::moved(shown.center())]).idle(2);
    assert!(drawn_in(&mut fixture, shown) > 0, "the visible layer's eye is drawn");

    fixture.frame(vec![pointer::moved(hidden.center())]).idle(2);
    assert_eq!(drawn_in(&mut fixture, hidden), 0, "the hidden layer's box stays empty under the pointer");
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
