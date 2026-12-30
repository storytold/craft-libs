//! `LayersPanel::effects_parts`: an app that lists no effects rows leaves out the `fx` badge, the effects disclosure and
//! the effects keys, and keeps the Effects filter, the row's description and the parts of a layer with Smart Filters.

use craft_layers::testing;
use craft_layers::ui::filter::{FilterBy, FilterObject, LayerFilter};
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::{LayersEvent, LayersPanel};
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerSelection};
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, Tracked};
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// The panel's room: wide enough for a row's parts and inside the 800 by 600 screen of a fixture.
const PANEL: Vec2 = Vec2::new(420.0, 560.0);
/// The sample tree's smart object with Smart Filters, and its pixel layer with effects.
const SMART: u32 = 6;
const STYLED: u32 = 7;

struct Rig {
    fixture: Fixture,
    events: Rc<RefCell<Vec<LayersEvent<u32>>>>,
}

impl Rig {
    /// The sample tree, its smart object given effects too, with the layer `active` selected; `parts` is the switch, or
    /// `None` for the panel's default.
    fn new(active: u32, parts: Option<bool>, filter: LayerFilter) -> Rig {
        let mut tree = FakeLayers::sample();
        tree.layer_mut(SMART).info.has_effects = true;
        tree.selection = LayerSelection::new(vec![active], Some(active), LayerPart::Pixels);
        let tree = Tracked::new(tree);
        let events = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&events);
        let mut filter = filter;
        let mut fixture = Fixture::new(move |ui| {
            let mut panel = LayersPanel::new(&tree).filter(Bind::bound(&mut filter));
            if let Some(on) = parts {
                panel = panel.effects_parts(on);
            }
            sink.borrow_mut().extend(panel.show(ui).events);
        });
        fixture.room(PANEL);
        fixture.settle();
        Rig { fixture, events }
    }

    fn row(&self, name: &str) -> Target {
        self.fixture.by_label(name).unwrap_or_else(|| panic!("no row named {name:?}"))
    }

    fn has_badge(&self, row: &str) -> bool {
        testing::fx_badge_rect(self.fixture.ctx(), self.row(row).node.into()).is_some()
    }

    fn has_disclosure(&self, row: &str) -> bool {
        self.fixture.by_label(&format!("Expand effects {row}")).is_some()
    }

    /// The effects opens and closes reported for Shift+Right then Shift+Left with the rows focused on `row`.
    fn effects_keys(&mut self, row: &str) -> Vec<(u32, bool)> {
        let target = self.row(row);
        self.fixture.click(&target).idle(2);
        self.events.borrow_mut().clear();
        self.fixture.key(Key::ArrowRight, Modifiers::SHIFT).idle(2);
        self.fixture.key(Key::ArrowLeft, Modifiers::SHIFT).idle(2);
        let events = self.events.borrow();
        events.iter().filter_map(|event| if let LayersEvent::FxOpen { layer, open, .. } = event { Some((*layer, *open)) } else { None }).collect()
    }
}

/// By default a layer with effects shows the badge and the disclosure and takes the effects keys. With the parts off its
/// row shows neither and the keys report nothing.
#[trial]
fn a_layer_with_effects_shows_no_badge_or_disclosure_with_the_parts_off() {
    for (parts, shown) in [(None, true), (Some(false), false)] {
        let mut rig = Rig::new(STYLED, parts, LayerFilter::default());
        assert_eq!((rig.has_badge("Styled"), rig.has_disclosure("Styled")), (shown, shown), "{parts:?}: the row's badge and disclosure");
        let keys = if shown { vec![(STYLED, true), (STYLED, false)] } else { vec![] };
        assert_eq!(rig.effects_keys("Styled"), keys, "{parts:?}: the effects keys");
    }
}

/// With the parts off a layer that has Smart Filters as well as effects keeps the disclosure and the keys, which open its
/// Smart Filter rows; only its `fx` badge goes.
#[trial]
fn a_layer_with_smart_filters_keeps_its_disclosure_with_the_parts_off() {
    let mut rig = Rig::new(SMART, Some(false), LayerFilter::default());
    assert!(!rig.has_badge("Smart Object"), "no fx badge");
    assert!(rig.has_disclosure("Smart Object"), "the disclosure of its Smart Filters");
    assert_eq!(rig.effects_keys("Smart Object"), [(SMART, true), (SMART, false)], "the keys open and close them");
}

/// With the parts off the Effects filter still lists the layers with effects, and their rows still name the effects in
/// the description.
#[trial]
fn the_effects_filter_and_the_row_description_stay_with_the_parts_off() {
    let mut filter = LayerFilter::default();
    filter.by = FilterBy::Objects;
    filter.objects = vec![FilterObject::Effects];
    let rig = Rig::new(STYLED, Some(false), filter);
    assert!(rig.fixture.by_label("Title").is_none(), "a layer without effects is filtered out");
    let said = rig.fixture.tree().description_of(rig.row("Styled").node).unwrap_or_default().to_owned();
    assert!(said.contains("Effects"), "the row's description names the effects: {said:?}");
}

/// The tooltips of the `fx` and link badges start with a capital.
#[trial]
fn the_effects_and_link_tooltips_start_with_a_capital() {
    let mut tree = FakeLayers::default();
    let mut info = LayerInfo::new("Styled", LayerKind::Pixel);
    info.has_effects = true;
    info.linked = true;
    tree.add(None, info, false);
    let tree = Tracked::new(tree);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayersPanel::new(&tree).show(ui);
    });
    fixture.room(PANEL);
    fixture.settle();
    let row = fixture.by_label("Styled").expect("the layer's row");
    let fx = testing::fx_badge_rect(fixture.ctx(), row.node.into()).expect("the fx badge").center();
    let link = fixture.by_label("Linked").expect("the link badge").center();
    for (at, name) in [(fx, "Effects"), (link, "Linked")] {
        fixture.frame(vec![pointer::moved(at)]).advance(DELAY).settle();
        assert!(fixture.texts().iter().any(|run| run.text == name), "the tooltip {name:?}: {:?}", fixture.texts());
    }
}
