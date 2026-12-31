//! A collapsed column's flyout floats its panel from its header: the menu's Float row or a drag of its tab floats the
//! shown panel, and so does the Float button, where the flyout was, when the dock turns it on
//! (`DockConfig::flyout_float_button`). The panel floats expanded, and the flyout closes. Dragging the band beside the
//! tabs or using the menu's group float row floats the group with the tab the flyout showed.

use craft_behavior::Axis;
use craft_behavior::dock::{Action, Column, DockEdge, Floating, Group, Layout, Node, Permissions, SplitSize, Workspace};
use craft_ui::buttons::Button;
use craft_ui::contract::overlay;
use craft_ui::contract::{Bind, BodyCx, PlainData, Role, Show as _, Tracked, Validity};
use craft_ui::docking::{DockConfig, DockEvent, DockPanels, HidePanels, PanelKey, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::env::Message;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, in_audit_run, trial};
use egui::{Modifiers, Pos2, Rect, Ui, UiBuilder, Vec2};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

const PANEL: usize = 21;
const OTHER: usize = 22;
/// A panel the host hides.
const HIDDEN: usize = 23;
/// A panel that stays docked.
const DOCKED: usize = 24;
/// A panel of another dock area.
const ELSEWHERE: usize = 25;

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

    /// The column replays where it can, as in an app whose panels have versions.
    fn content(&self, _: &usize) -> Option<u64> {
        Some(0)
    }
}

type Held = Rc<RefCell<Arc<Workspace<usize>>>>;
type Events = Rc<RefCell<Vec<DockEvent<usize>>>>;
/// What the host says of a workspace the dock writes.
type Check = fn(&Arc<Workspace<usize>>) -> Validity<Arc<Workspace<usize>>>;
/// Where a drag starts in what the fixture shows.
type Place<'a> = &'a dyn Fn(&Fixture) -> Pos2;

/// An End dock column collapsed to icons that holds a group of each of `panels`, with [`PANEL`]'s flyout open: the
/// fixture, the workspace it edits and the events it reports from there on. The dock leaves the Float button off.
fn open_flyout(panels: &[usize]) -> (Fixture, Held, Events) {
    open_flyout_with(panels, DockConfig::default(), |_| Validity::Ok)
}

/// [`open_flyout`] with the dock's `config` and the workspace the host's `check` accepts.
fn open_flyout_with(panels: &[usize], config: DockConfig, check: Check) -> (Fixture, Held, Events) {
    open_flyout_in(Layout::new(Some(Node::dock(DockEdge::End, vec![collapsed(panels)])), Vec::new()), config, check)
}

/// A collapsed column of a group of each of `panels`.
fn collapsed(panels: &[usize]) -> Column<usize> {
    Column::new(panels.iter().map(|panel| Group::new(vec![*panel], 0)).collect()).with_width(240.0).with_iconic(true)
}

/// [`open_flyout_with`] with [`PANEL`] in a collapsed column of `layout`, whose [`HIDDEN`] panel the host hides.
fn open_flyout_in(layout: Layout<usize>, config: DockConfig, check: Check) -> (Fixture, Held, Events) {
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout))));
    let events: Events = Rc::default();
    let (held, heard, specs) = (Rc::clone(&workspace), Rc::clone(&events), Tracked::new(Named));
    let keep = Tracked::new([PANEL, OTHER, DOCKED].iter().map(PanelKey::of).collect::<BTreeSet<_>>());
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow().clone();
        let bound = Bind::bound(&mut workspace).check(check);
        let config = config.clone().panel_menu_always(true);
        let out = DockArea::new("Dock", bound, &specs, &mut Body, config).hide(HidePanels::Except(&keep)).show(ui);
        heard.borrow_mut().extend(out.events);
        *held.borrow_mut() = workspace;
    });
    open_in(&mut fixture);
    events.borrow_mut().clear();
    (fixture, workspace, events)
}

/// Shows `fixture` and opens the flyout of [`PANEL`]'s icon.
fn open_in(fixture: &mut Fixture) {
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    let icon = fixture.by_label(&format!("Panel {PANEL}")).expect("the iconic column's icon").rect.center();
    fixture.click_at(icon).settle();
}

/// The rect of the node of `role` named `name`.
fn rect_of(fixture: &Fixture, role: Role, name: &str) -> Rect {
    let node = fixture.by_role(role).into_iter().find(|node| fixture.tree().name_of(node.node) == Some(name));
    node.unwrap_or_else(|| panic!("{name} shows")).rect
}

/// A point over the body of [`PANEL`]'s open flyout, whose button is the one nearest its tab.
fn over_flyout(fixture: &Fixture) -> Pos2 {
    let tab = rect_of(fixture, Role::TAB, &format!("Panel {PANEL}")).center();
    let buttons = fixture.by_role(Role::BUTTON).into_iter().filter(|node| fixture.tree().name_of(node.node) == Some("Inside"));
    let near = buttons.map(|node| node.rect.center()).min_by(|a, b| a.distance(tab).total_cmp(&b.distance(tab)));
    near.expect("the flyout's body shows")
}

/// Drags the flyout's tab to `to`, in empty room.
fn drag_tab_out(fixture: &mut Fixture, to: Pos2) {
    let from = rect_of(fixture, Role::TAB, &format!("Panel {PANEL}")).center();
    drag(fixture, from, to);
}

/// Drags what lies at `from` to `to`.
fn drag(fixture: &mut Fixture, from: Pos2, to: Pos2) {
    fixture.frame(vec![moved(from)]).frame(vec![press(from)]);
    for step in 1..=4 {
        fixture.frame(vec![moved(from + (to - from) * (step as f32 / 4.0))]);
    }
    fixture.frame(vec![release(to)]).settle();
}

/// A tab, a group and another group's icon let go over an open flyout stay where they are, and with Ctrl or Cmd held they
/// float there, also in a dock that floats nothing on an empty drop.
#[trial]
fn a_drop_over_an_open_flyout_floats_only_with_the_key() {
    let from_tab = |fixture: &Fixture| rect_of(fixture, Role::TAB, &format!("Panel {PANEL}")).center();
    let from_group = |fixture: &Fixture| {
        let tab = rect_of(fixture, Role::TAB, &format!("Panel {PANEL}"));
        Pos2::new(tab.right() + 20.0, tab.center().y)
    };
    let from_icon = |fixture: &Fixture| rect_of(fixture, Role::BUTTON, &format!("Panel {OTHER}")).center();
    let sources: [(&str, Place<'_>); 3] = [("tab", &from_tab), ("group", &from_group), ("icon", &from_icon)];
    let mut wrong = Vec::new();
    for (what, from) in sources {
        for (modifiers, on_empty, floats) in [(Modifiers::NONE, true, 0), (Modifiers::COMMAND, true, 1), (Modifiers::COMMAND, false, 1)] {
            let config = DockConfig::default().float_on_empty_drop(on_empty);
            let (mut fixture, workspace, _) = open_flyout_with(&[PANEL, OTHER], config, |_| Validity::Ok);
            let (from, to) = (from(&fixture), fixture.by_label("Inside").expect("the flyout's body shows").rect.center());
            fixture.hold(modifiers);
            drag(&mut fixture, from, to);
            let windows = workspace.borrow().layout().floating.len();
            if windows != floats {
                wrong.push(format!("{what} with {modifiers:?}, float on empty {on_empty}: {windows} windows, not {floats}"));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// A tab alone in its collapsed floating window moves the window, also from over the window's own flyout.
#[trial]
fn a_tab_alone_in_its_window_moves_it_from_over_its_flyout() {
    let at = Rect::from_min_size(Pos2::new(300.0, 100.0), Vec2::new(40.0, 120.0));
    let layout = Layout::new(None, vec![Floating::new(1, collapsed(&[PANEL]), at)]);
    let (mut fixture, workspace, _) = open_flyout_in(layout, DockConfig::default(), |_| Validity::Ok);
    let before = window(&workspace);
    let to = fixture.by_label("Inside").expect("the flyout's body shows").rect.center();
    drag_tab_out(&mut fixture, to);
    let after = window(&workspace);
    assert_eq!(after.id, before.id, "the window is the same one");
    assert_ne!(after.rect.min, before.rect.min, "the window moved");
}

/// With Ctrl or Cmd a tab leaves the panel the host hides behind in its window, over a flyout as over empty room.
#[trial]
fn a_tab_floated_over_a_flyout_leaves_the_hidden_panel_of_its_window() {
    for in_flyout in [false, true] {
        let column = Column::new(vec![Group::new(vec![OTHER, HIDDEN], 0)]);
        let at = Rect::from_min_size(Pos2::new(60.0, 60.0), Vec2::new(260.0, 200.0));
        let docked = Node::dock(DockEdge::End, vec![collapsed(&[PANEL])]);
        let layout = Layout::new(Some(docked), vec![Floating::new(1, column, at)]);
        let (mut fixture, workspace, _) = open_flyout_in(layout, DockConfig::default(), |_| Validity::Ok);
        let from = rect_of(&fixture, Role::TAB, &format!("Panel {OTHER}")).center();
        let to = if in_flyout { over_flyout(&fixture) } else { Pos2::new(500.0, 500.0) };
        fixture.hold(Modifiers::COMMAND);
        drag(&mut fixture, from, to);
        let held = workspace.borrow();
        let windows: Vec<Vec<usize>> = held.layout().floating.iter().map(|window| window.panels().copied().collect()).collect();
        assert_eq!(windows, [vec![HIDDEN], vec![OTHER]], "over the flyout: {in_flyout}");
    }
}

/// A tab of another dock area let go over an open flyout does what it does over a docked panel of that area: the area takes
/// nothing, with and without Ctrl or Cmd.
#[trial]
fn a_tab_of_another_area_does_over_a_flyout_what_it_does_over_a_docked_panel() {
    for modifiers in [Modifiers::NONE, Modifiers::COMMAND] {
        let floats = [false, true].map(|in_flyout| {
            let held = |root| Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
            let split =
                Node::split(Axis::X, SplitSize::FixedSecond(40.0), Node::tabs(vec![DOCKED], 0), Node::dock(DockEdge::End, vec![collapsed(&[PANEL])]));
            let areas = [held(split), held(Node::tabs(vec![OTHER, ELSEWHERE], 0))];
            let (shown, specs) = (areas.clone(), Tracked::new(Named));
            let mut fixture = Fixture::new(move |ui| {
                for (index, workspace) in shown.iter().enumerate() {
                    let half = Rect::from_min_size(Pos2::new(600.0 * index as f32, 0.0), Vec2::new(600.0, 600.0));
                    ui.scope_builder(UiBuilder::new().max_rect(half), |ui| {
                        let mut held = workspace.borrow().clone();
                        DockArea::new(format!("Dock {index}"), Bind::bound(&mut held), &specs, &mut Body, DockConfig::default()).show(ui);
                        *workspace.borrow_mut() = held;
                    });
                }
            });
            open_in(&mut fixture);
            let before = areas[0].borrow().layout().clone();
            let from = rect_of(&fixture, Role::TAB, &format!("Panel {OTHER}")).center();
            let docked = rect_of(&fixture, Role::TAB, &format!("Panel {DOCKED}")).center() + Vec2::new(0.0, 200.0);
            let to = if in_flyout { over_flyout(&fixture) } else { docked };
            fixture.hold(modifiers);
            drag(&mut fixture, from, to);
            assert_eq!(*areas[0].borrow().layout(), before, "{modifiers:?}, over the flyout: {in_flyout}");
            areas[1].borrow().layout().floating.len()
        });
        assert_eq!(floats[0], floats[1], "{modifiers:?}: the windows of the tab's own area");
    }
}

/// While a drag rests over the open flyout of a floating window, the docked panels do not run again.
#[trial]
fn a_drag_at_rest_over_a_windows_flyout_leaves_the_docked_tree_at_rest() {
    struct Counted(Rc<Cell<usize>>);
    impl DockPanels<usize> for Counted {
        fn body(&mut self, panel: &usize, ui: &mut Ui, cx: &mut BodyCx<'_>) {
            if *panel == DOCKED && !in_audit_run(ui.ctx()) {
                self.0.set(self.0.get() + 1);
            }
            Body.body(panel, ui, cx);
        }

        fn content(&self, _: &usize) -> Option<u64> {
            Some(0)
        }
    }
    let at = Rect::from_min_size(Pos2::new(300.0, 100.0), Vec2::new(40.0, 120.0));
    let layout = Layout::new(Some(Node::tabs(vec![DOCKED], 0)), vec![Floating::new(1, collapsed(&[PANEL]), at)]);
    let (mut workspace, specs, runs) = (Arc::new(Workspace::new(layout)), Tracked::new(Named), Rc::new(Cell::new(0)));
    let mut panels = Counted(Rc::clone(&runs));
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, DockConfig::default()).show(ui);
    });
    open_in(&mut fixture);
    let from = rect_of(&fixture, Role::TAB, &format!("Panel {PANEL}")).center();
    let over = over_flyout(&fixture);
    fixture.frame(vec![moved(from)]).frame(vec![press(from)]);
    for step in 1..=4 {
        fixture.frame(vec![moved(from.lerp(over, step as f32 / 4.0))]);
    }
    fixture.frame(vec![]);
    assert!(runs.replace(0) > 0, "the docked panel showed");
    for _ in 0..4 {
        fixture.frame(vec![]);
    }
    assert_eq!(runs.get(), 0, "the docked panel's runs while the pointer rests");
}

/// The window [`PANEL`] floats in.
fn window(workspace: &Held) -> Floating<usize> {
    let shown = workspace.borrow();
    shown.layout().floating.iter().find(|window| window.contains(&PANEL)).cloned().expect("the panel floats in a window of its own")
}

fn assert_floats_open(workspace: &Held, events: &Events, from: &str) {
    let window = window(workspace);
    assert!(!window.column.iconic, "{from}: the panel floats expanded: {window:?}");
    let closed = events.borrow().iter().filter(|event| matches!(event, DockEvent::FlyoutChanged { panel: None, .. })).count();
    assert_eq!(closed, 1, "{from}: the flyout closes once: {:?}", events.borrow());
}

/// The flyout's Float button floats the shown panel in a window over the room the flyout took, and the flyout closes.
#[trial]
fn the_flyouts_float_button_floats_the_panel_where_the_flyout_was() {
    let config = DockConfig::default().flyout_float_button(true);
    let (mut fixture, workspace, events) = open_flyout_with(&[PANEL], config, |_| Validity::Ok);
    let float = fixture.by_label("Float").expect("the flyout's header shows the Float button").rect;
    let inside = fixture.by_label("Inside").expect("the flyout shows the panel").rect;
    let flyout = float.union(inside);
    fixture.click_at(float.center()).settle();

    let rect = window(&workspace).rect;
    assert!(rect.intersects(flyout), "the window {rect:?} stands where the flyout {flyout:?} was");
    assert_floats_open(&workspace, &events, "Float button");
}

/// A dock that leaves the setting off shows the flyout's header without a Float button.
#[trial]
fn a_flyout_has_no_float_button_by_default() {
    let (fixture, _, _) = open_flyout(&[PANEL]);
    assert!(fixture.by_label("Inside").is_some(), "the flyout shows the panel");
    assert!(fixture.by_label("Float").is_none(), "the flyout's header shows no Float button");
}

/// A drag of the flyout's tab into empty room floats the only panel of a collapsed dock column expanded, as the flyout
/// showed it.
#[trial]
fn a_tab_dragged_out_of_a_flyout_floats_its_panel_expanded() {
    let to = Pos2::new(400.0, 300.0);
    let (mut fixture, workspace, events) = open_flyout(&[PANEL]);
    drag_tab_out(&mut fixture, to);
    assert!(window(&workspace).rect.contains(to), "the window lands under the pointer: {:?}", window(&workspace));
    assert_floats_open(&workspace, &events, "tab drag");
}

/// A collapsed column with one group of `panels`, its first tab active, and a flyout the host opens on `PANEL`. The
/// host hides the panels other than `PANEL` and `OTHER`.
fn bound_flyout(panels: &[usize]) -> (Fixture, Held, Events) {
    let column = Column::new(vec![Group::new(panels.to_vec(), 0)]).with_width(300.0).with_iconic(true);
    let layout = Layout::new(Some(Node::dock(DockEdge::End, vec![column])), Vec::new());
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout))));
    let events: Events = Rc::default();
    let (held, heard, specs) = (Rc::clone(&workspace), Rc::clone(&events), Tracked::new(Named));
    let mut open = Some(PANEL);
    let keep = Tracked::new(BTreeSet::from([PanelKey::of(&PANEL), PanelKey::of(&OTHER)]));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow().clone();
        let config = DockConfig::default().panel_menu_always(true);
        let mut body = Body;
        let area = DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut body, config).hide(HidePanels::Except(&keep));
        let out = area.flyout(Bind::bound(&mut open)).show(ui);
        heard.borrow_mut().extend(out.events);
        *held.borrow_mut() = workspace;
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    events.borrow_mut().clear();
    (fixture, workspace, events)
}

/// Drags the band beside the flyout's tabs into empty room.
fn drag_group_out(fixture: &mut Fixture) {
    let tab = rect_of(fixture, Role::TAB, &format!("Panel {PANEL}"));
    let from = tab.right_center() + Vec2::new(tab.height(), 0.0);
    let to = Pos2::new(400.0, 300.0);
    fixture.drag_at(from, to - from).settle();
}

fn assert_group_floats_open(workspace: &Held, events: &Events, from: &str) {
    assert_floats_open(workspace, events, from);
    let window = window(workspace);
    let [group] = window.groups() else { panic!("one group floats: {window:?}") };
    assert!(group.panels.contains(&OTHER) && group.panels.contains(&PANEL), "both tabs float together: {group:?}");
    assert_eq!(group.active_panel(), Some(&PANEL), "the window shows the tab the host opened");
}

/// Dragging the band beside the flyout's tabs floats the group with the tab the host opened.
#[trial]
fn a_group_dragged_out_of_a_bound_flyout_keeps_its_shown_tab() {
    let (mut fixture, workspace, events) = bound_flyout(&[OTHER, PANEL]);
    drag_group_out(&mut fixture);
    assert_group_floats_open(&workspace, &events, "band drag");
}

/// The menu floats the entire group and selects the flyout's tab even when another tab was active.
#[trial]
fn float_group_in_a_bound_flyouts_menu_keeps_its_shown_tab() {
    let (mut fixture, workspace, events) = bound_flyout(&[OTHER, PANEL]);
    pick_menu_row(&mut fixture, "Float Tab Group");
    assert_group_floats_open(&workspace, &events, "Float Tab Group row");
}

/// The group's active tab is one the host hides: the floated group still selects the flyout's tab, not the hidden one.
#[trial]
fn a_group_floated_from_a_flyout_selects_its_shown_tab_over_a_hidden_one() {
    let (mut fixture, workspace, events) = bound_flyout(&[HIDDEN, PANEL, OTHER]);
    pick_menu_row(&mut fixture, "Float Tab Group");
    assert_group_floats_open(&workspace, &events, "Float Tab Group row beside a hidden tab");
}

/// Picks the row `name` of the flyout's panel menu.
fn pick_menu_row(fixture: &mut Fixture, name: &str) {
    let menu = rect_of(fixture, Role::BUTTON, "Panel Menu");
    fixture.click_at(menu.center()).idle(2);
    let row = rect_of(fixture, Role::MENU_ITEM, name);
    fixture.click_at(row.center()).settle();
}

/// The Float row of the flyout's menu floats the only panel of a collapsed dock column expanded.
#[trial]
fn float_in_a_flyouts_menu_floats_its_panel_expanded() {
    let (mut fixture, workspace, events) = open_flyout(&[PANEL]);
    pick_menu_row(&mut fixture, "Float");
    assert_floats_open(&workspace, &events, "Float row");
}

/// A panel dragged out of the flyout of a column with another panel floats expanded and leaves the other collapsed in
/// the dock.
#[trial]
fn a_panel_that_leaves_a_shared_columns_flyout_leaves_the_rest_collapsed() {
    let (mut fixture, workspace, events) = open_flyout(&[PANEL, OTHER]);
    drag_tab_out(&mut fixture, Pos2::new(400.0, 300.0));
    assert_floats_open(&workspace, &events, "tab drag");
    assert!(workspace.borrow().layout().opens_in_flyout(&OTHER), "the other panel stays an icon");
}

/// A column that expands with its flyout open closes the flyout, so collapsing it again shows its icons alone.
#[trial]
fn a_flyout_stays_closed_when_its_column_expands_and_collapses_again() {
    let (mut fixture, workspace, events) = open_flyout(&[PANEL]);
    for iconic in [false, true] {
        let mut shown = Workspace::clone(&workspace.borrow());
        shown.apply(Action::set_iconic(PANEL, iconic), false, |_| Permissions::ALL).expect("the column takes the change");
        *workspace.borrow_mut() = Arc::new(shown);
        fixture.settle();
    }
    assert!(fixture.by_label("Inside").is_none(), "no flyout opens by itself");
    assert!(matches!(events.borrow().as_slice(), [DockEvent::FlyoutChanged { panel: None, .. }]), "one close: {:?}", events.borrow());
}

type DockColumns = &'static [&'static [usize]];

/// A host that binds the flyout to [`PANEL`] at first. Its check refuses `refused` and replaces the first panel of
/// `fixed` with the second. It hides the dock while `hidden` and hides [`OTHER`] while `hides_other`. When `ends` is
/// set, it calls `end_popups` after showing the dock and then applies `columns_after_end` if set.
#[derive(Clone, Default)]
struct Checked {
    workspace: Held,
    open: Rc<Cell<Option<usize>>>,
    refused: Rc<Cell<Option<Option<usize>>>>,
    fixed: Rc<Cell<Option<(usize, usize)>>>,
    hidden: Rc<Cell<bool>>,
    hides_other: Rc<Cell<bool>>,
    ends: Rc<Cell<bool>>,
    columns_after_end: Rc<Cell<Option<DockColumns>>>,
    events: Events,
}

impl Checked {
    /// Gives the dock a collapsed column of one group for each of `columns`.
    fn dock(&self, columns: &[&[usize]]) {
        let column = |panels: &&[usize]| Column::new(vec![Group::new(panels.to_vec(), 0)]).with_width(300.0).with_iconic(true);
        let layout = Layout::new(Some(Node::dock(DockEdge::End, columns.iter().map(column).collect())), Vec::new());
        *self.workspace.borrow_mut() = Arc::new(Workspace::new(layout));
    }

    /// The dock with a collapsed column of one group of `panels`, whose flyout shows.
    fn fixture(&self, panels: &[usize]) -> Fixture {
        self.fixture_of(&[panels])
    }

    /// The dock with a collapsed column of one group for each of `columns`, one of which shows its flyout.
    fn fixture_of(&self, columns: &[&[usize]]) -> Fixture {
        self.dock(columns);
        let keep = Tracked::new(BTreeSet::from([PanelKey::of(&PANEL), PanelKey::of(&HIDDEN)]));
        self.open.set(Some(PANEL));
        let (host, specs) = (self.clone(), Tracked::new(Named));
        let mut fixture = Fixture::new(move |ui| {
            if host.hidden.get() {
                return;
            }
            let mut open = host.open.get();
            let flyout = Bind::bound(&mut open).check_with((host.refused.get(), host.fixed.get()), |(refused, fixed), open| match fixed {
                _ if *refused == Some(*open) => Validity::Refuse(Message::new("The flyout stays as it is")),
                Some((from, to)) if *open == Some(*from) => Validity::Fix(Some(*to)),
                _ => Validity::Ok,
            });
            let mut workspace = host.workspace.borrow().clone();
            let hide = if host.hides_other.get() { HidePanels::Except(&keep) } else { HidePanels::None };
            let mut body = Body;
            let area = DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut body, DockConfig::default()).hide(hide);
            let out = area.flyout(flyout).show(ui);
            host.events.borrow_mut().extend(out.events);
            *host.workspace.borrow_mut() = workspace;
            host.open.set(open);
            if host.ends.take() {
                overlay::end_popups(ui.ctx());
                if let Some(columns) = host.columns_after_end.take() {
                    host.dock(columns);
                }
            }
        });
        fixture.room(Vec2::new(1200.0, 600.0)).settle();
        assert!(fixture.by_label("Inside").is_some(), "the bound value shows the flyout");
        fixture
    }

    fn assert_unchanged(&self) {
        assert_eq!(self.open.get(), Some(PANEL), "the value still names the panel");
        let events = self.events.borrow();
        assert!(!events.iter().any(|event| matches!(event, DockEvent::FlyoutChanged { .. })), "no event says the value changed: {events:?}");
    }
}

/// The host closes a flyout with `end_popups` while the check of its binding refuses an empty value: the flyout stays
/// closed, no event says the value changed, and the column clears the value once the check takes it.
#[trial]
fn an_ended_flyout_stays_closed_while_the_hosts_check_refuses_the_clear() {
    let host = Checked::default();
    let mut fixture = host.fixture(&[PANEL]);
    host.refused.set(Some(None));
    host.ends.set(true);
    fixture.idle(12);
    host.assert_unchanged();
    assert!(fixture.by_label("Inside").is_none(), "the flyout stays closed after the refused clear");
    host.hidden.set(true);
    fixture.idle(4).advance(5.0).idle(4);
    host.hidden.set(false);
    fixture.idle(4);
    host.assert_unchanged();
    assert!(fixture.by_label("Inside").is_none(), "the flyout stays closed after the dock was hidden");
    host.refused.set(None);
    fixture.idle(4);
    assert_eq!(host.open.get(), None, "the column clears the value once the check takes it");
    assert!(fixture.by_label("Inside").is_none(), "and opens nothing");
}

/// A flyout that the host closed while its binding refuses the clear stays closed when its column takes another place in the
/// dock, by a column before it that is hidden, shown again, removed or inserted.
#[trial]
fn an_ended_flyout_stays_closed_when_the_columns_before_its_own_change() {
    let host = Checked::default();
    let mut fixture = host.fixture_of(&[&[OTHER], &[PANEL]]);
    host.refused.set(Some(None));
    host.ends.set(true);
    fixture.idle(12);
    let assert_closed = |fixture: &mut Fixture, change: &str| {
        fixture.idle(12);
        host.assert_unchanged();
        assert!(fixture.by_label(&format!("Panel {PANEL}")).is_some(), "{change}: the panel's icon shows");
        assert!(fixture.by_label("Inside").is_none(), "{change}: the flyout stays closed");
    };
    assert_closed(&mut fixture, "the refused clear");
    host.hides_other.set(true);
    assert_closed(&mut fixture, "the column before it hidden");
    host.hides_other.set(false);
    assert_closed(&mut fixture, "that column shown again");
    host.dock(&[&[PANEL]]);
    assert_closed(&mut fixture, "that column removed");
    host.dock(&[&[HIDDEN], &[PANEL]]);
    assert_closed(&mut fixture, "a column inserted before it");
    host.refused.set(None);
    fixture.idle(4);
    assert_eq!(host.open.get(), None, "the column clears the value once the check takes it");
    assert!(fixture.by_label("Inside").is_none(), "and opens nothing");
}

/// The host removes or inserts a preceding column in the pass it closes the flyout. The flyout stays closed with
/// either check result, and the column clears the value if the check takes the clear.
#[trial]
fn a_flyout_ended_as_its_column_takes_another_place_stays_closed() {
    let changes: [(&str, DockColumns, DockColumns); 2] =
        [("removed", &[&[OTHER], &[PANEL]], &[&[PANEL]]), ("inserted", &[&[PANEL]], &[&[HIDDEN], &[PANEL]])];
    for (change, before, after) in changes {
        for refused in [Some(None), None] {
            let host = Checked::default();
            let mut fixture = host.fixture_of(before);
            host.refused.set(refused);
            host.columns_after_end.set(Some(after));
            host.ends.set(true);
            fixture.idle(12);
            assert!(fixture.by_label("Inside").is_none(), "{change}, refuses {refused:?}: the flyout stays closed");
            assert_eq!(host.open.get(), refused.map(|_| PANEL), "{change}, refuses {refused:?}: the bound value follows the check");
        }
    }
}

/// The check takes the clear in the same pass that a removed column gives the column of the closed flyout another place:
/// the column clears the value and opens nothing.
#[trial]
fn a_column_clears_the_ended_value_in_the_pass_it_takes_another_place() {
    let host = Checked::default();
    let mut fixture = host.fixture_of(&[&[OTHER], &[PANEL]]);
    host.refused.set(Some(None));
    host.ends.set(true);
    fixture.idle(12);
    host.assert_unchanged();
    host.refused.set(None);
    host.dock(&[&[PANEL]]);
    fixture.idle(12);
    assert_eq!(host.open.get(), None, "the column clears the value");
    assert!(fixture.by_label("Inside").is_none(), "and opens nothing");
}

/// A click on another tab of a flyout whose binding refuses that panel leaves the value, and no event says it changed.
#[trial]
fn a_tab_the_hosts_check_refuses_reports_no_change_of_the_flyout() {
    let host = Checked::default();
    let mut fixture = host.fixture(&[PANEL, OTHER]);
    host.refused.set(Some(Some(OTHER)));
    let tab = rect_of(&fixture, Role::TAB, &format!("Panel {OTHER}"));
    fixture.click_at(tab.center()).settle();
    host.assert_unchanged();
    host.refused.set(None);
    let tab = rect_of(&fixture, Role::TAB, &format!("Panel {OTHER}"));
    fixture.click_at(tab.center()).settle();
    assert_eq!(host.open.get(), Some(OTHER), "a click the check takes switches the flyout");
}

/// A click on the icon of a panel for which the check of the host's binding gives another one opens the flyout of that
/// one, although the check refuses that panel as a proposal of its own.
#[trial]
fn a_panel_the_hosts_check_gives_for_an_icon_is_not_checked_again() {
    let host = Checked::default();
    let mut fixture = host.fixture(&[PANEL, OTHER]);
    host.open.set(None);
    fixture.settle();
    assert!(fixture.by_label("Inside").is_none(), "the flyout closes with the value");
    host.fixed.set(Some((OTHER, PANEL)));
    host.refused.set(Some(Some(PANEL)));
    host.events.borrow_mut().clear();
    let icon = fixture.by_label(&format!("Panel {OTHER}")).expect("the iconic column's icon").rect.center();
    fixture.click_at(icon).settle();
    assert_eq!(host.open.get(), Some(PANEL), "the binding takes the panel its check gave");
    assert!(fixture.by_label("Inside").is_some(), "its flyout shows");
    let events = host.events.borrow();
    assert!(matches!(events.as_slice(), [DockEvent::FlyoutChanged { panel: Some(PANEL), .. }]), "one change to that panel: {events:?}");
}

/// A host that refuses the float keeps the panel in its column, and its flyout stays open.
#[trial]
fn a_float_the_host_refuses_leaves_the_flyout_open() {
    let config = DockConfig::default().flyout_float_button(true);
    let (mut fixture, workspace, events) = open_flyout_with(&[PANEL], config, |workspace| {
        if workspace.layout().floating.is_empty() { Validity::Ok } else { Validity::Refuse(Message::new("Panels stay docked")) }
    });
    let stays_open = |fixture: &Fixture, from: &str| {
        assert!(workspace.borrow().layout().opens_in_flyout(&PANEL), "{from}: the panel stays in its collapsed column");
        assert!(fixture.by_label("Inside").is_some(), "{from}: its flyout still shows it");
        assert!(events.borrow().is_empty(), "{from}: no event says the flyout closed: {:?}", events.borrow());
    };
    drag_tab_out(&mut fixture, Pos2::new(400.0, 300.0));
    stays_open(&fixture, "tab drag");
    let float = fixture.by_label("Float").expect("the flyout's header shows the Float button").rect;
    fixture.click_at(float.center()).settle();
    stays_open(&fixture, "Float button");
}
