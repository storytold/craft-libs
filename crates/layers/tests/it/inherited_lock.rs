//! Inherited locks are dimmed indicators, while a layer's own lock keeps its action.

use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::{LayerColumn, LayersEvent, LayersPanel};
use craft_layers::ui::tree::{LayerInfo, LayerKind};
use craft_ui::contract::Tracked;
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Color32, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type Tree = Rc<RefCell<Tracked<FakeLayers>>>;
type Events = Rc<RefCell<Vec<LayersEvent<u32>>>>;

fn panel(lock_column: bool) -> (Fixture, Tree, Events, Rc<Cell<Color32>>) {
    let mut tree = FakeLayers::default();
    for (name, own, inherited) in [("Own", true, false), ("Inherited", false, true), ("Both", true, true), ("Open", false, false)] {
        let mut info = LayerInfo::new(name, LayerKind::Pixel);
        info.locks.all = own;
        info.inherited_lock = inherited;
        if inherited {
            info.description = Some("Locked by group".into());
        }
        tree.add(None, info, false);
    }
    let tree = Rc::new(RefCell::new(Tracked::new(tree)));
    let events = Rc::new(RefCell::new(Vec::new()));
    let disabled = Rc::new(Cell::new(Color32::TRANSPARENT));
    let (shown, seen, ink) = (Rc::clone(&tree), Rc::clone(&events), Rc::clone(&disabled));
    let mut fixture = Fixture::new(move |ui| {
        let [r, g, b, a] = Env::of(ui).tokens.tokens().color.text.disabled.0;
        ink.set(Color32::from_rgba_unmultiplied(r, g, b, a));
        seen.borrow_mut().extend(LayersPanel::new(&shown.borrow()).lock_column(lock_column).show(ui).events);
    });
    fixture.room(Vec2::new(420.0, 560.0));
    fixture.settle();
    (fixture, tree, events, disabled)
}

fn node(fixture: &Fixture, label: &str) -> Target {
    fixture.by_label(label).unwrap_or_else(|| panic!("the {label} node"))
}

fn icon_colors(fixture: &mut Fixture, cell: Rect) -> Vec<Color32> {
    fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Mesh(mesh) if cell.contains(mesh.calc_bounds().center()) => Some(mesh.vertices.iter().map(|vertex| vertex.color)),
            _ => None,
        })
        .flatten()
        .filter(|color| color.a() > 0)
        .collect()
}

#[trial]
fn inherited_lock_is_dimmed_described_and_removed_when_the_host_unlocks_it() {
    let (mut fixture, tree, _, disabled) = panel(false);
    let own = node(&fixture, "Unlock Own").rect;
    let inherited = node(&fixture, "Inherited");
    let inherited_cell = Rect::from_x_y_ranges(own.x_range(), inherited.rect.y_range());
    let open_cell = Rect::from_x_y_ranges(own.x_range(), node(&fixture, "Open").rect.y_range());
    let colors = icon_colors(&mut fixture, inherited_cell);
    assert!(!colors.is_empty() && colors.iter().all(|color| *color == disabled.get()), "the inherited icon uses disabled ink: {colors:?}");
    assert!(fixture.tree().description_of(inherited.node).is_some_and(|description| description.contains("Locked by group")));
    assert!(fixture.by_label("Unlock Inherited").is_none(), "the parent owns the inherited lock");
    assert!(fixture.by_label("Unlock Both").is_some(), "a child's own lock still offers Unlock");
    assert!(icon_colors(&mut fixture, open_cell).is_empty(), "an unlocked row has no lock indicator");

    for layer in &mut tree.borrow_mut().layers {
        layer.info.inherited_lock = false;
        layer.info.description = None;
    }
    fixture.settle();
    assert!(icon_colors(&mut fixture, inherited_cell).is_empty(), "clearing inheritance removes its indicator");
    assert!(fixture.by_label("Unlock Own").is_some() && fixture.by_label("Unlock Both").is_some(), "own locks remain");
}

#[trial]
fn an_inherited_only_lock_column_is_on_and_cannot_be_toggled() {
    let (mut fixture, _, events, disabled) = panel(true);
    let inherited = node(&fixture, "Lock Inherited");
    assert!(fixture.tree().is_disabled_key(inherited.node));
    let colors = icon_colors(&mut fixture, inherited.rect);
    assert!(!colors.is_empty() && colors.iter().all(|color| *color == disabled.get()), "the inherited lock cell is visible and dimmed");
    events.borrow_mut().clear();
    fixture.click(&inherited).settle();
    assert!(
        !events.borrow().iter().any(|event| matches!(event, LayersEvent::Toggle(toggle) if toggle.column == LayerColumn::Lock)),
        "the inherited cell sends no lock edit"
    );
    let own = node(&fixture, "Lock Both");
    assert!(!fixture.tree().is_disabled_key(own.node), "own lock editing stays available");
    fixture.click(&own).settle();
    assert!(
        events.borrow().iter().any(|event| matches!(event, LayersEvent::Toggle(toggle) if toggle.column == LayerColumn::Lock)),
        "an own lock still sends its edit"
    );
}
