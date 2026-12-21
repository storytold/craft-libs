//! A collapsed column's flyout floats its panel from its header when the dock turns the Float button on
//! (`DockConfig::flyout_float_button`): the button floats the shown panel where the flyout was and closes the flyout.
//! Without the setting the header has no Float button.

use craft_behavior::dock::{Column, DockEdge, Group, Layout, Node, Workspace};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, BodyCx, PlainData, Show as _, Tracked};
use craft_ui::docking::{DockConfig, DockEvent, DockPanels, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::testing::{Fixture, trial};
use egui::{Ui, Vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const PANEL: usize = 21;

#[derive(PlainData)]
struct Named;

impl PanelSpecs<usize> for Named {
    fn spec(&self, panel: &usize) -> PanelSpec {
        PanelSpec::new(format!("Panel {panel}"))
    }
}

/// The panel's body: one button, which marks where the panel shows.
struct Body;

impl DockPanels<usize> for Body {
    fn body(&mut self, _: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        Button::new("Inside").show(ui);
    }
}

/// A dock whose only column is collapsed to icons, showing `PANEL`, with its flyout open.
struct Opened {
    /// The dock's workspace, as the dock last wrote it.
    workspace: Rc<RefCell<Arc<Workspace<usize>>>>,
    /// The events the dock reported.
    events: Rc<RefCell<Vec<DockEvent<usize>>>>,
    fixture: Fixture,
}

/// Shows the dock with `config` and opens `PANEL`'s flyout from its icon.
fn open_flyout(config: DockConfig) -> Opened {
    let mut iconic = Column::new(vec![Group::new(vec![PANEL], 0)]).with_width(240.0);
    iconic.iconic = true;
    let layout = Layout::new(Some(Node::dock(DockEdge::End, vec![iconic])), Vec::new());
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout))));
    let events: Rc<RefCell<Vec<DockEvent<usize>>>> = Rc::default();
    let (held, heard, specs) = (Rc::clone(&workspace), Rc::clone(&events), Tracked::new(Named));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow().clone();
        let out = DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut Body, config.clone()).show(ui);
        heard.borrow_mut().extend(out.events);
        *held.borrow_mut() = workspace;
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    let icon = fixture.by_label(&format!("Panel {PANEL}")).expect("the iconic column's icon").rect.center();
    fixture.click_at(icon).settle();
    Opened { workspace, events, fixture }
}

/// The flyout's Float button floats the shown panel in a window over the room the flyout took, and the flyout closes.
#[trial]
fn the_flyouts_float_button_floats_the_panel_where_the_flyout_was() {
    let Opened { workspace, events, mut fixture } = open_flyout(DockConfig::default().flyout_float_button(true));

    let float = fixture.by_label("Float").expect("the flyout's header shows the Float button").rect;
    let inside = fixture.by_label("Inside").expect("the flyout shows the panel").rect;
    let flyout = float.union(inside);
    events.borrow_mut().clear();
    fixture.click_at(float.center()).settle();

    let window = workspace.borrow().layout().floating.iter().find(|window| window.contains(&PANEL)).map(|window| window.rect);
    let window = window.expect("the panel floats in a window of its own");
    assert!(window.intersects(flyout), "the window {window:?} stands where the flyout {flyout:?} was");
    let closed = events.borrow().iter().any(|event| matches!(event, DockEvent::FlyoutChanged { panel: None, .. }));
    assert!(closed, "the flyout closed: {:?}", events.borrow());
}

/// A dock that leaves the setting off shows the flyout's header without a Float button.
#[trial]
fn a_flyout_has_no_float_button_by_default() {
    let Opened { fixture, .. } = open_flyout(DockConfig::default());
    assert!(fixture.by_label("Inside").is_some(), "the flyout shows the panel");
    assert!(fixture.by_label("Float").is_none(), "the flyout's header shows no Float button");
}
