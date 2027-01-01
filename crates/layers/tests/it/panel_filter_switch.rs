//! storytold/photocraft#18186, #10882: `LayersPanel::filter_switch` draws the bar's on/off switch; switched off, the
//! rows list every layer while the criteria stay; switched on, the filter lists again and deselects what it hides.

use craft_behavior::SelectionChange;
use craft_layers::ui::filter::{FilterBy, LayerFilter};
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::{LayersEvent, LayersPanel};
use craft_layers::ui::tree::{LayerPart, LayerSelection};
use craft_ui::contract::{Bind, Tracked, Validity};
use craft_ui::runtime::env::Message;
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const SWITCH: &str = "Turn layer filtering on or off";
const ROOM: Vec2 = Vec2::new(400.0, 560.0);
/// Every layer of [`FakeLayers::boards`], top first.
const BOARDS: [&str; 12] = ["Cover", "Title", "Trees", "Oak", "Pine", "Back", "Grass", "Shapes", "Circle", "Linked Logo", "Loose", "Background"];

type Shared<T> = Rc<RefCell<T>>;

struct Rig {
    fixture: Fixture,
    tree: Shared<Tracked<FakeLayers>>,
    filter: Shared<LayerFilter>,
    on: Shared<bool>,
    events: Shared<Vec<LayersEvent<u32>>>,
    switched: Rc<Cell<Option<bool>>>,
}

/// The artboard tree filtered by Group, the switch on and bound; see [`rig_with`].
fn rig() -> Rig {
    rig_with(true, false)
}

/// The artboard tree filtered by Group, the switch on. `bound`: the switch writes through its binding; otherwise the
/// host passes it as a given value and stores the panel's reported toggle after the pass. `refuse_on`: the binding's
/// check refuses turning the switch on.
fn rig_with(bound: bool, refuse_on: bool) -> Rig {
    let tree = Rc::new(RefCell::new(Tracked::new(FakeLayers::boards())));
    let filter = Rc::new(RefCell::new({
        let mut filter = LayerFilter::default();
        filter.by = FilterBy::Group;
        filter
    }));
    let on = Rc::new(RefCell::new(true));
    let events: Shared<Vec<LayersEvent<u32>>> = Rc::default();
    let switched = Rc::new(Cell::new(None));
    let (shown, by, switch, sink, told) = (Rc::clone(&tree), Rc::clone(&filter), Rc::clone(&on), Rc::clone(&events), Rc::clone(&switched));
    let mut fixture = Fixture::new(move |ui| {
        let tree = shown.borrow();
        let (mut filter, mut on) = (by.borrow_mut(), switch.borrow_mut());
        let given = *on;
        let switch = if bound { Bind::bound(&mut *on) } else { Bind::given(given) };
        let switch =
            if refuse_on { switch.check(|on: &bool| if *on { Validity::Refuse(Message::new("Not now")) } else { Validity::Ok }) } else { switch };
        let out = LayersPanel::new(&*tree).filter(Bind::bound(&mut *filter)).filter_switch(switch).show(ui);
        if let Some(now) = out.filter_switched {
            told.set(Some(now));
            if !bound {
                *on = now;
            }
        }
        sink.borrow_mut().extend(out.events);
    });
    fixture.room(ROOM);
    fixture.settle();
    Rig { fixture, tree, filter, on, events, switched }
}

impl Rig {
    fn rows(&self) -> Vec<&'static str> {
        let mut shown: Vec<(f32, &str)> = BOARDS.iter().filter_map(|label| self.fixture.by_label(label).map(|t| (t.rect.top(), *label))).collect();
        shown.sort_by(|a, b| a.0.total_cmp(&b.0));
        shown.into_iter().map(|(_, label)| label).collect()
    }

    fn id(&self, name: &str) -> u32 {
        self.tree.borrow().layers.iter().find(|layer| layer.info.name == name).map(|layer| layer.id).expect("the layer is in the tree")
    }

    fn toggle(&mut self) {
        let switch = self.fixture.by_label(SWITCH).expect("the panel draws the switch");
        self.fixture.click(&switch);
        self.fixture.idle(3);
    }

    fn selects(&self) -> Vec<SelectionChange<u32>> {
        self.events
            .borrow_mut()
            .drain(..)
            .filter_map(|event| if let LayersEvent::Select(select) = event { Some(select.change) } else { None })
            .collect()
    }
}

/// Off lists every layer and keeps the criteria; on lists by them again.
#[trial]
fn switched_off_the_rows_list_every_layer_and_the_criteria_stay() {
    let mut rig = rig();
    let filtered = rig.rows();
    assert!(filtered.len() < BOARDS.len(), "Group hides the layers outside groups: {filtered:?}");
    rig.toggle();
    assert!(!*rig.on.borrow(), "the click turns the switch off");
    assert_eq!(rig.switched.get(), Some(false), "the output reports the toggle");
    assert!(rig.rows().len() > filtered.len(), "switched off, more rows: {:?}", rig.rows());
    assert_eq!(rig.filter.borrow().by, FilterBy::Group, "the criteria stay");
    rig.toggle();
    assert!(*rig.on.borrow());
    assert_eq!(rig.switched.get(), Some(true));
    assert_eq!(rig.rows(), filtered, "switched on, the filter lists as before");
}

/// Turning the switch on deselects the layers the filter hides, as an edit in the bar does; off deselects nothing.
#[trial]
fn switching_on_deselects_what_the_filter_hides() {
    switching_on_deselects(rig());
}

/// The same through a switch the host passes as a given value: the toggle counts in the pass it happens.
#[trial]
fn switching_on_a_given_switch_deselects_what_the_filter_hides() {
    switching_on_deselects(rig_with(false, false));
}

/// A toggle the switch's check refuses changes nothing: the switch stays off, every row stays listed, and no layer is
/// deselected.
#[trial]
fn a_refused_switch_on_lists_and_deselects_nothing() {
    let mut rig = rig_with(true, true);
    rig.toggle();
    assert!(!*rig.on.borrow(), "turning off is allowed");
    let (loose, oak) = (rig.id("Loose"), rig.id("Oak"));
    rig.tree.borrow_mut().selection = LayerSelection::new(vec![oak, loose], Some(loose), LayerPart::Pixels);
    rig.fixture.idle(3);
    rig.selects();
    let all = rig.rows();
    rig.switched.set(None);
    rig.toggle();
    assert!(!*rig.on.borrow(), "the check keeps the switch off");
    assert_eq!(rig.switched.get(), None, "no toggle is reported");
    assert_eq!(rig.rows(), all, "every row stays listed");
    assert!(rig.selects().is_empty(), "nothing is deselected");
}

fn switching_on_deselects(mut rig: Rig) {
    rig.toggle();
    let (loose, oak) = (rig.id("Loose"), rig.id("Oak"));
    rig.tree.borrow_mut().selection = LayerSelection::new(vec![oak, loose], Some(loose), LayerPart::Pixels);
    rig.fixture.idle(3);
    rig.selects();
    rig.toggle();
    let changes = rig.selects();
    assert!(
        !changes.is_empty() && changes.iter().all(|change| *change == SelectionChange::Set(vec![oak])),
        "Loose is hidden, Oak stays: {changes:?}"
    );
    rig.toggle();
    assert!(rig.selects().is_empty(), "switching off hides nothing");
}
