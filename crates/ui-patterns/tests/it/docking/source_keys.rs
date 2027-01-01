//! The keys a dock area's host gives the access nodes of its dock sources (`DockPanels::source_key`) and of its groups'
//! panel menu buttons (`DockPanels::menu_key`), so a script finds each by the host's name.

use super::Numbered;
use craft_behavior::Axis;
use craft_behavior::dock::{Column, DockEdge, Floating, Group, Layout, Node, SplitSize, Workspace};
use craft_ui::contract::{Bind, BodyCx, Role, Tracked};
use craft_ui::docking::{DividerKind, DockConfig, DockPanels, DockSource, SourceKind};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::windows::ResizeEdge;
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// The start dock's column: a group over a group.
const UPPER: usize = 1;
const LOWER: usize = 2;
/// The split: a group of two tabs beside a group of one.
const LEFT: usize = 3;
const LEFT_TWO: usize = 4;
const RIGHT: usize = 5;
/// The floating window's panel.
const FLOATING: usize = 6;

/// A host that names its sources and menu buttons in FilmCraft's form, or gives no key.
struct Host {
    keyed: bool,
}

impl DockPanels<usize> for Host {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn source_key(&self, source: &SourceKind<usize>) -> Option<Arc<str>> {
        self.keyed.then(|| key_of(source)).flatten()
    }

    fn source_hint(&self, source: &SourceKind<usize>) -> Option<craft_ui::runtime::env::Label> {
        (self.keyed && matches!(source, SourceKind::Divider(_))).then(|| "Drag to resize the panels".into())
    }

    fn menu_key(&self, panel: &usize) -> Option<Arc<str>> {
        self.keyed.then(|| Arc::from(format!("panel.menu.{panel}")))
    }

    fn panel_key(&self, panel: &usize) -> Option<Arc<str>> {
        self.keyed.then(|| Arc::from(format!("panel.{panel}")))
    }
}

/// The host's key of `source`: one per source the area draws here (the right grip only, of the window's grips).
fn key_of(source: &SourceKind<usize>) -> Option<Arc<str>> {
    let key = match source {
        SourceKind::Tab(panel) => format!("panel.tab.{panel}"),
        SourceKind::GroupBar(panel) => format!("panel.drag.{panel}"),
        SourceKind::WindowGrip(panel) => format!("panel.float.{panel}"),
        SourceKind::WindowResize(panel, ResizeEdge::Right) => format!("panel.resize.{panel}"),
        SourceKind::Divider(DividerKind::Split(path)) => {
            format!("dock.gutter.{}", path.iter().map(|second| if *second { '1' } else { '0' }).collect::<String>())
        }
        SourceKind::Divider(DividerKind::Groups(panel)) => format!("dock.groups.{panel}"),
        SourceKind::Divider(DividerKind::ColumnEdge(panel)) => format!("dock.edge.{panel}"),
        _ => return None,
    };
    Some(key.into())
}

/// A start dock whose column holds two groups, a split of two tab groups, and one floating window.
fn layout() -> Layout<usize> {
    let start = Node::dock(DockEdge::Start, vec![Column::new(vec![Group::new(vec![UPPER], 0), Group::new(vec![LOWER], 0)])]);
    let middle = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![LEFT, LEFT_TWO], 0), Node::tabs(vec![RIGHT], 0));
    let root = Node::split(Axis::X, SplitSize::Ratio(0.25), start, middle);
    let window = Floating::single(FLOATING as u64, vec![FLOATING], 0, Rect::from_min_size(Pos2::new(420.0, 200.0), Vec2::new(220.0, 180.0)));
    Layout::new(Some(root), vec![window])
}

/// The area over `layout` with a host that keys or not, settled; the sources it reported in its last pass.
fn shown(keyed: bool) -> (Fixture, Vec<DockSource<usize>>) {
    let reported: Rc<RefCell<Vec<DockSource<usize>>>> = Rc::default();
    let seen = Rc::clone(&reported);
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = Arc::new(Workspace::new(layout()));
        let specs = Tracked::new(Numbered);
        let mut host = Host { keyed };
        let config = DockConfig::default().panel_menu_always(true);
        *seen.borrow_mut() = DockArea::new("Keys", Bind::bound(&mut workspace), &specs, &mut host, config).show(ui).sources;
    });
    fixture.room(Vec2::new(1000.0, 640.0));
    fixture.settle();
    let sources = reported.borrow().clone();
    (fixture, sources)
}

// Under titled headers each docked member's title is its tab: a Tab node keyed with the host's tab key, a lone panel's
// too, and a click on the title of a panel behind the shown one brings that panel forward. The floating window that
// names its one panel carries the panel's menu button in its title row, keyed with the host's menu key. Guards against
// titled headers that drew the shown title as plain text and dropped the tabs' and the window menu's keys (L-224).
#[trial]
fn titled_headers_keep_each_title_a_keyed_tab_and_the_window_menu_keyed() {
    let picks: Rc<RefCell<Vec<usize>>> = Rc::default();
    let seen = Rc::clone(&picks);
    let mut workspace = Arc::new(Workspace::new(layout()));
    let specs = Tracked::new(Numbered);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = Host { keyed: true };
        let config = DockConfig::default().titled_headers(true).panel_menu_always(true);
        let output = DockArea::new("Keys", Bind::bound(&mut workspace), &specs, &mut host, config).show(ui);
        seen.borrow_mut().extend(output.picked);
    });
    fixture.room(Vec2::new(1000.0, 640.0));
    fixture.settle();
    let tree = fixture.tree();
    for panel in [UPPER, LOWER, LEFT, LEFT_TWO, RIGHT] {
        let key = format!("panel.tab.{panel}");
        let nodes = tree.find_key(&key);
        assert_eq!(nodes.len(), 1, "one title carries the host's tab key {key}");
        assert_eq!(tree.role_of(nodes[0]), Some(Role::TAB), "the title keyed {key} is a tab");
    }
    assert_eq!(tree.find_key(&format!("panel.menu.{FLOATING}")).len(), 1, "the named window's menu button carries the host's menu key");
    assert!(tree.find_key(&format!("panel.{LEFT_TWO}")).is_empty(), "the panel behind the shown one is not shown yet");

    let behind = tree.find_key(&format!("panel.tab.{LEFT_TWO}")).first().and_then(|node| tree.bounds_of(*node)).expect("the title's bounds");
    fixture.click_at(behind.center()).settle();
    assert!(picks.borrow().contains(&LEFT_TWO), "a click on its title picks the panel behind: {:?}", picks.borrow());
    let tree = fixture.tree();
    assert_eq!(tree.find_key(&format!("panel.{LEFT_TWO}")).len(), 1, "the clicked panel comes forward");
    assert!(tree.find_key(&format!("panel.{LEFT}")).is_empty(), "the panel shown before goes behind it");
}

// Under titled headers the floating window that names its one panel carries that panel's menu in its title row, and the
// row's actions answer a script as the panel's own header did: the menu button has its hint, and the menu it opens keys
// its rows under the host's rows key (`<key>.dock`, `<key>.minimize`). Guards against a window menu whose rows took no
// keys and title-row buttons with no hint (cycle 27: journeys 7 and 19, the hint sweep).
#[trial]
fn a_titled_window_menu_keys_its_rows_and_hints_its_buttons() {
    let mut workspace = Arc::new(Workspace::new(layout()));
    let specs = Tracked::new(Numbered);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = Host { keyed: true };
        let config = DockConfig::default().titled_headers(true).panel_menu_always(true).group_order_items(true);
        let _ = DockArea::new("Keys", Bind::bound(&mut workspace), &specs, &mut host, config).show(ui);
    });
    fixture.room(Vec2::new(1000.0, 640.0));
    fixture.settle();
    let button = format!("panel.menu.{FLOATING}");
    let tree = fixture.tree();
    let found = tree.find_key(&button);
    assert_eq!(found.len(), 1, "the named window's menu button carries the host's menu key");
    assert!(tree.hinted(found[0]), "the window's menu button has its hint");
    assert!(tree.find_key(&format!("{button}.dock")).is_empty(), "the menu's rows are not shown while it is closed");

    let at = tree.bounds_of(found[0]).expect("the menu button's bounds");
    fixture.click_at(at.center()).settle();
    let tree = fixture.tree();
    for row in ["dock", "minimize"] {
        assert_eq!(tree.find_key(&format!("{button}.{row}")).len(), 1, "the open window menu keys its {row} row under the host's key");
    }
}

// Driven through a dock area and its host: each source the area reports (its tabs, group bars, the floating window's
// move band and grip, the split's and the column's dividers) is found by the key the host's `source_key` gives it, and
// each docked group's panel menu button by the key `menu_key` gives its shown panel. With a host that gives no key, no
// node carries one of those keys.
#[trial]
fn dock_sources_carry_their_host_keys() {
    let (fixture, sources) = shown(true);
    let keyed: Vec<(&SourceKind<usize>, Arc<str>)> = sources.iter().filter_map(|source| Some((&source.kind, key_of(&source.kind)?))).collect();
    let drawn = |kind: fn(&SourceKind<usize>) -> bool| keyed.iter().any(|(source, _)| kind(source));
    assert!(drawn(|kind| matches!(kind, SourceKind::Tab(_))), "the area reports a tab: {sources:#?}");
    assert!(drawn(|kind| matches!(kind, SourceKind::GroupBar(_))), "the area reports a group bar");
    assert!(drawn(|kind| matches!(kind, SourceKind::WindowGrip(_))), "the area reports the window's move band");
    assert!(drawn(|kind| matches!(kind, SourceKind::WindowResize(..))), "the area reports the window's right grip");
    assert!(drawn(|kind| matches!(kind, SourceKind::Divider(DividerKind::Split(_)))), "the area reports the split's divider");
    assert!(drawn(|kind| matches!(kind, SourceKind::Divider(DividerKind::Groups(_)))), "the area reports the column's divider");
    assert!(drawn(|kind| matches!(kind, SourceKind::Divider(DividerKind::ColumnEdge(_)))), "the area reports the column's edge");
    let tree = fixture.tree();
    for (source, key) in &keyed {
        assert_eq!(tree.find_key(key).len(), 1, "one node carries the host's key {key} of {source:?}");
    }
    let menus: Vec<String> = [UPPER, LOWER, LEFT, RIGHT].iter().map(|panel| format!("panel.menu.{panel}")).collect();
    for key in &menus {
        assert_eq!(tree.find_key(key).len(), 1, "one panel menu button carries the host's key {key}");
    }
    // Each group, docked or floating, carries the key of the panel it shows, around that panel's tab; a panel behind
    // another tab is not found.
    let bounds = |key: &str| tree.find_key(key).first().and_then(|node| tree.bounds_of(*node));
    let groups: Vec<String> = [UPPER, LOWER, LEFT, RIGHT, FLOATING].iter().map(|panel| format!("panel.{panel}")).collect();
    for panel in [UPPER, LOWER, LEFT, RIGHT, FLOATING] {
        let key = format!("panel.{panel}");
        assert_eq!(tree.find_key(&key).len(), 1, "one group carries the host's key {key}");
        if let (Some(group), Some(tab)) = (bounds(&key), bounds(&format!("panel.tab.{panel}"))) {
            assert!(group.contains_rect(tab), "the node keyed {key} is the group around its tab");
        }
    }
    assert!(tree.find_key(&format!("panel.{LEFT_TWO}")).is_empty(), "a panel behind another tab carries no group key");

    // Each divider (the split's handle, the column's divider and its edge) carries the hint `source_hint` gives it.
    for (source, key) in keyed.iter().filter(|(source, _)| matches!(source, SourceKind::Divider(_))) {
        let node = tree.find_key(key).first().copied().expect("the divider is found by its key");
        assert!(tree.hinted(node), "the divider {source:?} carries the host's hint");
    }

    let (fixture, sources) = shown(false);
    let tree = fixture.tree();
    let keys = sources.iter().filter_map(|source| key_of(&source.kind)).map(|key| key.to_string()).chain(menus).chain(groups);
    for key in keys {
        assert!(tree.find_key(&key).is_empty(), "with no host key no node carries {key}");
    }
}
