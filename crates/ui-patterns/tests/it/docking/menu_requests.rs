//! A host's request to open a group's panel menu (`open_panel_menu`), driven through a dock area and its host.

use super::Numbered;
use craft_behavior::dock::{Action, Layout, Node, Workspace};
use craft_ui::contract::{Bind, BodyCx, Role, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, open_panel_menu};
use craft_ui::patterns::dock::DockArea;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Pos2, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// A panel no group of the area shows.
const UNSHOWN: usize = 9;

/// A host whose header items ask once for the panel menu of the panel `ask` names, at `at`.
struct Host {
    ask: Rc<Cell<Option<usize>>>,
    at: Pos2,
}

impl DockPanels<usize> for Host {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn group_header(&mut self, _: &[usize], _: usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if let Some(panel) = self.ask.take() {
            open_panel_menu(ui.ctx(), panel, self.at);
        }
    }
}

/// A dock area of one group of two tabs, settled; `ask` sets the panel the host's header items ask for.
fn area(at: Pos2) -> (Fixture, Rc<Cell<Option<usize>>>) {
    let ask: Rc<Cell<Option<usize>>> = Rc::default();
    let asking = Rc::clone(&ask);
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![1usize, 2], 0)), Vec::new())));
        let specs = Tracked::new(Numbered);
        let mut host = Host { ask: Rc::clone(&asking), at };
        let config = DockConfig::default().panel_menu_always(true);
        let _ = DockArea::new("Requests", Bind::bound(&mut workspace), &specs, &mut host, config).show(ui);
    });
    fixture.room(Vec2::new(600.0, 400.0));
    fixture.settle();
    (fixture, ask)
}

// A request made from the group's own header items, which run after the group read its requests for the pass, opens
// the group's panel menu at the request's point in a later pass, once: an Escape closes it for good.
#[trial]
fn a_request_from_a_header_item_opens_the_group_panel_menu_at_its_point() {
    let at = Pos2::new(200.0, 160.0);
    let (mut fixture, ask) = area(at);
    assert!(fixture.by_role(Role::MENU).is_empty(), "no menu before the request");

    ask.set(Some(2));
    fixture.settle();
    let menus = fixture.by_role(Role::MENU);
    assert_eq!(menus.len(), 1, "the request opens the group's panel menu");
    assert!(menus[0].rect.expand(12.0).contains(at), "the menu {:?} opens at the request's point {at:?}", menus[0].rect);

    fixture.key(Key::Escape, Modifiers::NONE).settle();
    fixture.idle(4);
    assert!(fixture.by_role(Role::MENU).is_empty(), "the request opened the menu once: closed, it stays closed");
}

// A request for a panel no group shows reaches no group: no menu opens, then or later.
#[trial]
fn a_request_for_a_panel_no_group_shows_opens_no_menu() {
    let (mut fixture, ask) = area(Pos2::new(200.0, 160.0));
    ask.set(Some(UNSHOWN));
    fixture.settle();
    fixture.idle(4);
    assert!(ask.get().is_none(), "the host's header items made the request");
    assert!(fixture.by_role(Role::MENU).is_empty(), "a request for an unshown panel opens no menu");
}

/// A host whose bodies ask once for the panel menu of the panel `ask` names: a group with hidden tabs shows no header
/// items.
struct BodyHost {
    ask: Rc<Cell<Option<usize>>>,
    at: Pos2,
}

impl DockPanels<usize> for BodyHost {
    fn body(&mut self, _: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if let Some(panel) = self.ask.take() {
            open_panel_menu(ui.ctx(), panel, self.at);
        }
    }
}

// A group whose tabs are hidden from its first pass is registered all the same: the host's request opens its panel menu
// at the request's point, and the menu's rows reach the group, which has no header to run its commands.
#[trial]
fn a_request_opens_the_panel_menu_of_a_group_with_hidden_tabs() {
    let at = Pos2::new(200.0, 160.0);
    let ask: Rc<Cell<Option<usize>>> = Rc::default();
    let asking = Rc::clone(&ask);
    let mut layout = Layout::new(Some(Node::tabs(vec![1usize, 2], 0)), Vec::new());
    layout.apply(Action::set_tabs_hidden(1, true)).unwrap();
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout))));
    let (held, specs) = (Rc::clone(&workspace), Tracked::new(Numbered));
    let mut fixture = Fixture::new(move |ui| {
        let mut host = BodyHost { ask: Rc::clone(&asking), at };
        let config = DockConfig::default().panel_menu_always(true);
        let mut shown = held.borrow().clone();
        let _ = DockArea::new("Requests", Bind::bound(&mut shown), &specs, &mut host, config).show(ui);
        *held.borrow_mut() = shown;
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    assert!(fixture.by_role(Role::MENU).is_empty(), "no menu before the request");

    ask.set(Some(2));
    fixture.settle();
    let menus = fixture.by_role(Role::MENU);
    assert_eq!(menus.len(), 1, "the request opens the group's panel menu");
    assert!(menus[0].rect.expand(12.0).contains(at), "the menu {:?} opens at the request's point {at:?}", menus[0].rect);

    let close = fixture.by_label("Close").expect("the menu's Close row");
    fixture.click(&close).settle();
    let left: Vec<usize> = workspace.borrow().layout().panels().into_iter().copied().collect();
    assert_eq!(left, vec![2], "Close reaches the group and closes its shown panel");
}
