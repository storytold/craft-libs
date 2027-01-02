//! The tab menu of `DockConfig::tab_context_menu`: a right click on a docked or floating group's tab opens the panel's
//! short menu; everything the option does not cover keeps the group's panel menu, and a collapsed column's icon keeps
//! the dock's own icon menu with the host's tab rows after it.

use craft_behavior::Axis;
use craft_behavior::Mixed;
use craft_behavior::PartKey;
use craft_behavior::dock::{Column, DockEdge, Floating, Group, Layout, Node, Permissions, SplitSize, StackEntry, Workspace};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, BodyCx, Entry, PlainData, Role, Show as _, Tracked};
use craft_ui::docking::{DockCommands, DockConfig, DockEvent, DockPanels, GroupAt, IconicMode, PanelSpec, PanelSpecs};
use craft_ui::menu::{GroupItem, PanelRow};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::commands::{self, CommandRef, FireSource};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The host's tab-menu rows carry this label, so the tests can see where the dock's rows end.
const HOST_ROW: &str = "Host Tab Rows";

/// The label of the host tab row the user hid.
const HIDDEN_ROW: &str = "Hidden Tab Row";

/// The panel that is the canvas, in the layouts that have one.
const CANVAS: usize = 9;

/// The panel specs: each panel named by its number, with one panel that may not close.
#[derive(PlainData, Default)]
struct Specs {
    /// A panel that may not close: its menu rows show greyed.
    uncloseable: Option<usize>,
    /// The host hides the dock's Close row, as a host that closes its own document in its place does.
    host_hides_close: bool,
    /// The host's tab rows end with a row the user hid.
    hidden_tab_row: bool,
    column_hide_tabs_row: bool,
}

impl PanelSpecs<usize> for Specs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        let spec = PanelSpec::new(format!("Panel {panel}"));
        if *panel == CANVAS { spec.canvas() } else { spec }
    }

    fn permissions(&self, panel: &usize) -> Permissions {
        if self.uncloseable == Some(*panel) { Permissions::ALL.closable(false) } else { Permissions::ALL }
    }
}

/// The host's views: empty bodies, and the menu rows that give the group its panel menu button. With `hides_close`
/// the host hides the dock's Close row through `show_dock_menu_command`; with `hidden_tab_row` its tab rows end with a
/// hidden one.
struct Panels {
    hides_close: bool,
    hidden_tab_row: bool,
    column_hide_tabs_row: bool,
    host_draws_group: bool,
}

impl DockPanels<usize> for Panels {
    fn show_dock_menu_command(&self, _: &usize, command: craft_ui::docking::DockCommands) -> bool {
        !(self.hides_close && command == craft_ui::docking::DockCommands::ClosePanel)
    }

    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn group_view(&mut self, panels: &[usize], _: usize, ui: &mut Ui, at: GroupAt, _: &mut BodyCx<'_>) -> Option<f32> {
        if !self.host_draws_group || panels != [0] {
            return None;
        }
        match at {
            GroupAt::Show(rect) => {
                Button::new("Host group").show(ui);
                Some(rect.height())
            }
            GroupAt::Measure(_) => Some(100.0),
        }
    }

    fn panel_rows(&mut self, _: &usize) -> Vec<PanelRow> {
        vec![PanelRow::Separator]
    }

    fn tab_rows(&mut self, _: &usize) -> Vec<PanelRow> {
        let mut rows = vec![PanelRow::Submenu(Label::from(HOST_ROW), Vec::new())];
        if self.hidden_tab_row {
            rows.push(PanelRow::hidden(PanelRow::Submenu(Label::from(HIDDEN_ROW), Vec::new())));
        }
        if self.column_hide_tabs_row {
            rows.push(PanelRow::Labelled(Label::from("Host Hide Tabs"), DockCommands::HideTabs.into()));
        }
        rows
    }
}

/// The right-click events at `at`, then the passes the popup needs to open.
fn right_click(fixture: &mut Fixture, at: Pos2) {
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.idle(3);
}

/// The workspace the bed edits, the flyout the area keeps open, and the events it reported.
type Held = Rc<RefCell<Arc<Workspace<usize>>>>;
type Open = Rc<RefCell<Option<usize>>>;
type Events = Rc<RefCell<Vec<DockEvent<usize>>>>;

/// The width of the collapsed column the trials use: no room for the panel names.
const ICONIC_COLUMN: f32 = 60.0;
/// The width of the expanded column the trials use.
const EXPANDED_COLUMN: f32 = 260.0;

/// As [`bed`], with the Start column given `column` points of the window's room. A collapsed column takes its saved
/// [`iconic_width`](craft_behavior::dock::Column::iconic_width), not that room: pass more than the usual 60 to get a
/// wide one, whose cells show their panel names.
fn bed_at(config: DockConfig, specs: Specs, iconic: bool, column: f32, auto: bool) -> (Fixture, Held, Open, Events) {
    let mut member = Column::new(vec![Group::new(vec![0, 1], 0)]);
    member.iconic = iconic;
    if iconic && column > ICONIC_COLUMN {
        member.width = Some(EXPANDED_COLUMN);
        member.iconic_width = Some(column);
    }
    let root = Node::split(Axis::X, SplitSize::FixedFirst(column), Node::dock(DockEdge::Start, vec![member]), Node::tabs(vec![2], 0));
    bed_over(config, specs, Layout::new(Some(root), Vec::new()), auto)
}

/// A dock with `config`: its specs `specs` over `layout`, the panel host `Panels` and Auto-Collapse on or off.
/// Returns the fixture, the workspace it edits, the flyout the area keeps open and the events it reported.
fn bed_over(config: DockConfig, specs: Specs, layout: Layout<usize>, auto: bool) -> (Fixture, Held, Open, Events) {
    bed_with_config(move || config.clone(), specs, layout, auto, || false)
}

fn bed_with_config(
    config: impl Fn() -> DockConfig + 'static,
    specs: Specs,
    layout: Layout<usize>,
    auto: bool,
    host_draws_group: impl Fn() -> bool + 'static,
) -> (Fixture, Held, Open, Events) {
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout))));
    let flyout = Rc::new(RefCell::new(None));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (held, open, taken) = (Rc::clone(&workspace), Rc::clone(&flyout), Rc::clone(&events));
    let (hides_close, hidden_tab_row, column_hide_tabs_row) = (specs.host_hides_close, specs.hidden_tab_row, specs.column_hide_tabs_row);
    let specs = Tracked::new(specs);
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = held.borrow().clone();
        let mut shown_flyout = *open.borrow();
        let mut panels = Panels { hides_close, hidden_tab_row, column_hide_tabs_row, host_draws_group: host_draws_group() };
        let mut area = DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut panels, config()).flyout(Bind::bound(&mut shown_flyout));
        if auto {
            area = area.auto_collapse();
        }
        let out = area.show(ui);
        *held.borrow_mut() = shown;
        *open.borrow_mut() = shown_flyout;
        taken.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    (fixture, workspace, flyout, events)
}

/// A dock with `config`: a Start dock column holding the group [0, 1] beside a framed group [2], `bed_at`'s usual
/// widths. Returns the fixture, the workspace it edits, the flyout the area keeps open and the events it reported.
fn bed(config: DockConfig, specs: Specs, iconic: bool, auto: bool) -> (Fixture, Held, Open, Events) {
    bed_at(config, specs, iconic, if iconic { ICONIC_COLUMN } else { EXPANDED_COLUMN }, auto)
}

/// The dock option on, with the group-order rows the measured host turns on.
fn option_on() -> DockConfig {
    DockConfig::default().tab_context_menu(true).group_order_items(true)
}

/// The row labels of a menu, top to bottom, found by their order on the screen.
fn menu_order(fixture: &Fixture, names: &[&str]) -> Vec<f32> {
    names.iter().map(|name| fixture.by_label(name).unwrap_or_else(|| panic!("the menu shows {name}")).center().y).collect()
}

fn assert_top_to_bottom(ys: &[f32], names: &[&str]) {
    let mut sorted = ys.to_vec();
    sorted.sort_by(f32::total_cmp);
    assert_eq!(ys, sorted.as_slice(), "the menu rows sit top to bottom in the measured order: {names:?}");
}

/// With the option on, a right click on a docked tab shows Close first, then Close Tab Group, Minimize, the
/// column's Collapse to Icons and Auto-Collapse Iconic Panels, and the host's rows last: the Float, Dock Panel,
/// Move Panel To and Float Tab Group rows leave this menu.
#[trial]
fn a_docked_tab_right_click_shows_the_short_tab_menu() {
    let (mut fixture, _workspace, _flyout, _events) = bed(option_on(), Specs::default(), false, false);
    let tab = fixture.by_label("Panel 0").expect("the docked group's tab");
    right_click(&mut fixture, tab.center());
    let names = ["Close", "Close Tab Group", "Minimize", "Collapse to Icons", "Auto-Collapse Iconic Panels", HOST_ROW];
    assert_top_to_bottom(&menu_order(&fixture, &names), &names);
    let auto = fixture.by_label("Auto-Collapse Iconic Panels").expect("the Auto-Collapse row");
    // A menu row carries its mark only while it is checked: off, the row has no checked state at all.
    assert_eq!(fixture.tree().toggled_of(auto.node), None, "the row is unchecked while the dock's setting is off");
    for gone in ["Float", "Float Tab Group", "Move Panel To"] {
        assert!(fixture.by_label(gone).is_none(), "{gone} leaves the docked tab menu");
    }
}

/// Only `DockConfig::hide_tabs_item` puts Hide Tabs in the menu. The row hides the strip and leaves the panels in place,
/// and a click on the corner mark shows the strip again.
#[trial]
fn the_hide_tabs_row_hides_the_strip_and_the_corner_mark_shows_it_again() {
    let (mut fixture, ..) = bed(option_on(), Specs::default(), false, false);
    let tab = fixture.by_label("Panel 0").expect("the docked group's tab");
    right_click(&mut fixture, tab.center());
    assert!(fixture.by_label("Hide Tabs").is_none(), "the row is off by default");

    let (mut fixture, workspace, ..) = bed(option_on().hide_tabs_item(true), Specs::default(), false, false);
    let hidden = || workspace.borrow().layout().tabs_hidden(&0);
    right_click(&mut fixture, tab.center());
    let row = fixture.by_label("Hide Tabs").expect("the Hide Tabs row");
    fixture.click(&row).settle();
    assert_eq!(hidden(), Some(true), "the row hides the strip");
    assert!(fixture.by_label("Panel 1").is_none(), "no tab shows");
    let mark = fixture.by_label("Show Tabs").expect("the corner mark");
    fixture.click(&mark).settle();
    assert_eq!(hidden(), Some(false), "the mark shows the strip again");
    assert!(fixture.by_label("Panel 1").is_some(), "the tabs are back");
}

#[trial]
fn hiding_tabs_hands_focus_to_show_tabs_only_from_that_strip() {
    for from_strip in [true, false] {
        let config = option_on().hide_tabs_item(true);
        let (mut fixture, workspace, ..) = bed(config, Specs::default(), false, false);
        let tab = fixture.by_label("Panel 0").expect("the group's tab");
        let other = fixture.by_label("Panel 2").expect("the other group's tab");
        let focused = if from_strip { &tab } else { &other };
        fixture.access(AccessActionKind::Focus, focused).settle();
        assert_eq!(fixture.tree().focused_key(), focused.node);
        if from_strip {
            assert!(commands::fire(fixture.ctx(), DockCommands::HideTabs, FireSource::Key));
        } else {
            Arc::make_mut(&mut *workspace.borrow_mut())
                .apply(craft_behavior::dock::Action::set_tabs_hidden(0, true), false, |_| Permissions::ALL)
                .unwrap();
        }
        fixture.settle();
        assert_eq!(workspace.borrow().layout().tabs_hidden(&0), Some(true));
        let mark = fixture.by_label("Show Tabs").expect("the corner mark");
        if from_strip {
            assert_eq!(fixture.tree().focused_key(), mark.node);
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(workspace.borrow().layout().tabs_hidden(&0), Some(false));
            let tab = fixture.by_label("Panel 0").expect("the tab is back");
            assert_eq!(fixture.tree().focused_key(), tab.node);
        } else {
            assert_eq!(fixture.tree().focused_key(), other.node);
        }
    }
}

/// Hide Tabs from a titled header that has key focus, on its title or its Close button, hands the focus to the mark, and
/// the mark hands it to the title.
#[trial]
fn hiding_a_focused_titled_header_hands_focus_to_show_tabs() {
    for (centered, stop) in [(false, "Panel 0"), (false, "Close Panel 0"), (true, "Panel 0"), (true, "Close Panel 0")] {
        let config = option_on().hide_tabs_item(true).titled_headers(true).centered_titled_headers(centered).tab_close_buttons(true);
        let (mut fixture, workspace, ..) = bed(config, Specs::default(), false, false);
        let from = fixture.by_label(stop).expect("the header's stop");
        fixture.access(AccessActionKind::Focus, &from).settle();
        assert_eq!(fixture.tree().focused_key(), from.node, "{stop} takes key focus, centered={centered}");
        assert!(commands::fire(fixture.ctx(), DockCommands::HideTabs, FireSource::Key));
        fixture.settle();
        assert_eq!(workspace.borrow().layout().tabs_hidden(&0), Some(true));
        let mark = fixture.by_label("Show Tabs").expect("the corner mark");
        assert_eq!(fixture.tree().focused_key(), mark.node, "the mark takes the focus of {stop}, centered={centered}");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(workspace.borrow().layout().tabs_hidden(&0), Some(false));
        let title = fixture.by_label("Panel 0").expect("the title is back");
        assert_eq!(fixture.tree().focused_key(), title.node, "the title takes the focus of the mark, centered={centered}");
    }
}

/// The tabs that show again take the key focus of the mark, but not one that a request moved elsewhere since the last pass.
#[trial]
fn tabs_that_show_again_leave_a_newer_focus_request_alone() {
    for asks in [false, true] {
        let (mut fixture, workspace, ..) = bed(option_on().hide_tabs_item(true), Specs::default(), false, false);
        let set_hidden = |hidden: bool| {
            Arc::make_mut(&mut *workspace.borrow_mut())
                .apply(craft_behavior::dock::Action::set_tabs_hidden(0, hidden), false, |_| Permissions::ALL)
                .unwrap();
        };
        let other = fixture.by_label("Panel 2").expect("the other group's tab");
        fixture.access(AccessActionKind::Focus, &other).settle();
        let (id, part) = fixture.focused_stop().expect("the other group's stop");
        set_hidden(true);
        fixture.settle();
        let mark = fixture.by_label("Show Tabs").expect("the corner mark");
        fixture.access(AccessActionKind::Focus, &mark).settle();
        assert_eq!(fixture.tree().focused_key(), mark.node, "the mark has key focus");

        set_hidden(false);
        if asks {
            assert!(focus::request(fixture.ctx(), part.map_or(FocusTarget::Id(id), |part| FocusTarget::Part(id, part))));
        }
        fixture.settle();
        let expected = if asks { "Panel 2" } else { "Panel 0" };
        let expected = fixture.by_label(expected).expect("the tab with key focus");
        assert_eq!(fixture.tree().focused_key(), expected.node, "asks={asks}");
    }
}

#[trial]
fn a_drop_on_a_hidden_tab_group_uses_its_body_zones() {
    for (hidden, into_body) in [(false, false), (true, false), (true, true)] {
        let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![0, 1], 0), Node::tabs(vec![2, 3], 0));
        let layout = Layout::new(Some(root), Vec::new());
        let (mut fixture, workspace, ..) = bed_over(option_on(), Specs::default(), layout, false);
        let header_y = fixture.by_label("Panel 0").expect("the tab before hiding").center().y;
        if hidden {
            Arc::make_mut(&mut *workspace.borrow_mut())
                .apply(craft_behavior::dock::Action::set_tabs_hidden(0, true), false, |_| Permissions::ALL)
                .unwrap();
            fixture.settle();
        }
        let from = fixture.by_label("Panel 2").expect("the tab to drag").center();
        let to = Pos2::new(300.0, if into_body { 300.0 } else { header_y });
        fixture.drag_hold_at(from, to - from);
        fixture.release_at(to).settle();

        let held = workspace.borrow();
        let layout = held.layout();
        let place = layout.place(&0).expect("the destination group");
        let Some(Node::Tabs { panels, tabs_hidden, .. }) = layout.node_of(&place) else { panic!("the destination stays a tab group") };
        assert_eq!(panels.contains(&2), !hidden || into_body, "hidden={hidden}, body={into_body}");
        assert_eq!(*tabs_hidden, hidden);
    }
}

#[trial]
fn a_column_bar_cannot_hide_the_tabs_of_a_host_drawn_group() {
    for host_drawn in [false, true] {
        let column = Column::new(vec![Group::new(vec![0], 0)]);
        let root = Node::dock(DockEdge::Start, vec![column]);
        let layout = Layout::new(Some(root), Vec::new());
        let specs = Specs { column_hide_tabs_row: true, ..Specs::default() };
        let (mut fixture, workspace, ..) = bed_with_config(option_on, specs, layout, false, move || host_drawn);
        assert_eq!(fixture.by_label("Host group").is_some(), host_drawn);
        let bar = fixture.by_label("Move panel column").expect("the column's bar").center();
        right_click(&mut fixture, bar);
        let row = fixture.by_label("Host Hide Tabs").expect("the host's command row");
        fixture.click(&row).settle();
        assert_eq!(workspace.borrow().layout().tabs_hidden(&0), Some(!host_drawn));
    }
}

/// A floating window whose title row names its lone panel has no strip to hide: its group offers no Hide Tabs, and one
/// that was hidden before shows no corner mark.
#[trial]
fn a_window_that_names_its_lone_panel_offers_no_hide_tabs() {
    for (titled, offered) in [(false, true), (true, false)] {
        let rect = Rect::from_min_size(Pos2::new(400.0, 200.0), Vec2::new(260.0, 200.0));
        let root = Node::tabs(vec![2], 0);
        let mut layout = Layout::new(Some(root), vec![Floating::single(1, vec![0], 0, rect)]);
        let config = option_on().hide_tabs_item(true).titled_headers(titled).native_windows(false);
        let mut states = Vec::new();
        for hidden in [false, true] {
            layout.apply(craft_behavior::dock::Action::set_tabs_hidden(0, hidden)).expect("the window's group takes the action");
            let (mut fixture, workspace, ..) = bed_over(config.clone(), Specs::default(), layout.clone(), false);
            states.push(fixture.by_label("Show Tabs").is_some());
            if !hidden {
                right_click(&mut fixture, rect.min + Vec2::new(40.0, 12.0));
                assert!(fixture.by_label("Dock Panel").is_some(), "the window title menu opened");
                assert_eq!(fixture.by_label("Hide Tabs").is_some(), offered, "titled {titled}: Hide Tabs row");
                if titled {
                    fixture.key(Key::Escape, Modifiers::NONE).settle();
                    let close = fixture.by_label("Close").expect("the window title's Close button");
                    fixture.access(AccessActionKind::Focus, &close).settle();
                    let before = workspace.borrow().layout().clone();
                    let _ = commands::fire(fixture.ctx(), DockCommands::HideTabs, FireSource::Menu);
                    fixture.settle();
                    assert_eq!(*workspace.borrow().layout(), before, "Hide Tabs leaves the titled window alone");
                }
            }
        }
        assert_eq!(states, vec![false, offered], "titled {titled}: only a strip that can show again has a mark");
    }
}

#[trial]
fn a_host_drawn_group_offers_no_hide_tabs_in_its_window_title_menu() {
    let rect = Rect::from_min_size(Pos2::new(400.0, 200.0), Vec2::new(260.0, 200.0));
    let layout = Layout::new(Some(Node::tabs(vec![2], 0)), vec![Floating::single(1, vec![0], 0, rect)]);
    let config = option_on().hide_tabs_item(true).titled_headers(false).native_windows(false);
    let (mut fixture, ..) = bed_with_config(move || config.clone(), Specs::default(), layout, false, || true);
    assert!(fixture.by_label("Host group").is_some(), "the host drew the floating group");
    right_click(&mut fixture, rect.min + Vec2::new(40.0, 12.0));
    assert!(fixture.by_label("Dock Panel").is_some(), "the window title menu opened");
    assert!(fixture.by_label("Hide Tabs").is_none(), "the host group has no dock tab strip to hide");
}

#[trial]
fn hide_tabs_queued_before_a_title_change_leaves_the_strip_state_alone() {
    let rect = Rect::from_min_size(Pos2::new(400.0, 200.0), Vec2::new(260.0, 200.0));
    let layout = Layout::new(Some(Node::tabs(vec![2], 0)), vec![Floating::single(1, vec![0], 0, rect)]);
    let titled = Rc::new(Cell::new(false));
    let shown = Rc::clone(&titled);
    let config = move || option_on().hide_tabs_item(true).titled_headers(shown.get()).native_windows(false);
    let (mut fixture, workspace, ..) = bed_with_config(config, Specs::default(), layout, false, || false);
    let close = fixture.by_label("Close").expect("the window title's Close button");
    fixture.access(AccessActionKind::Focus, &close).settle();
    assert_eq!(fixture.tree().focused_key(), close.node, "the title keeps focus in the window's command scope");
    assert!(commands::fire(fixture.ctx(), DockCommands::HideTabs, FireSource::Menu), "the untitled window accepts Hide Tabs");
    titled.set(true);
    fixture.settle();
    let output = craft_ui::runtime::frame::take_output(fixture.ctx());
    assert!(output.delivered.iter().any(|fired| fired.command == CommandRef::from(DockCommands::HideTabs)), "the window received Hide Tabs");
    assert_eq!(workspace.borrow().layout().tabs_hidden(&0), Some(false), "the delivered command leaves the titled group's strip state alone");
}

#[trial]
fn hide_tabs_queued_before_the_host_draws_the_group_leaves_its_strip_state_alone() {
    let rect = Rect::from_min_size(Pos2::new(400.0, 200.0), Vec2::new(260.0, 200.0));
    let layout = Layout::new(Some(Node::tabs(vec![2], 0)), vec![Floating::single(1, vec![0], 0, rect)]);
    let config = || option_on().hide_tabs_item(true).titled_headers(false).native_windows(false);
    let host_draws = Rc::new(Cell::new(false));
    let shown = Rc::clone(&host_draws);
    let (mut fixture, workspace, ..) = bed_with_config(config, Specs::default(), layout, false, move || shown.get());
    assert!(fixture.by_label("Panel 0").is_some(), "the dock draws the window's tab");
    let close = fixture.by_label("Close").expect("the window title's Close button");
    fixture.access(AccessActionKind::Focus, &close).settle();
    assert_eq!(fixture.tree().focused_key(), close.node);
    assert!(commands::fire(fixture.ctx(), DockCommands::HideTabs, FireSource::Menu), "the window accepts Hide Tabs while the dock draws its group");

    host_draws.set(true);
    fixture.settle();
    assert!(fixture.by_label("Host group").is_some(), "the host now draws the group");
    let output = craft_ui::runtime::frame::take_output(fixture.ctx());
    assert!(output.delivered.iter().any(|fired| fired.command == CommandRef::from(DockCommands::HideTabs)), "the window received Hide Tabs");
    assert_eq!(workspace.borrow().layout().tabs_hidden(&0), Some(false), "the queued command leaves the saved strip state alone");
}

/// A right-clicked tab's Close row closes the panel, and its group's row stays only in the panel menu.
#[trial]
fn a_tab_menu_close_row_closes_the_panel() {
    let (mut fixture, workspace, _flyout, _events) = bed(option_on(), Specs::default(), false, false);
    let tab = fixture.by_label("Panel 0").expect("the docked group's tab");
    right_click(&mut fixture, tab.center());
    let close = fixture.by_label("Close").expect("the tab menu's Close row");
    fixture.click(&close).idle(3);
    let mut panels: Vec<usize> = workspace.borrow().layout().panels().into_iter().copied().collect();
    panels.sort_unstable();
    assert_eq!(panels, vec![1, 2], "Close closes the panel of the group the tab sits in");
    assert!(fixture.by_label(HOST_ROW).is_none(), "the menu closed with the row");
}

/// Points in the empty room of the docked group's tab row: just right of its last tab, and just left of its panel menu
/// button, which is the band the group is dragged by.
fn empty_room(fixture: &Fixture) -> [Pos2; 2] {
    let last = fixture.by_label("Panel 1").expect("the group's last tab").rect;
    let button = fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .filter(|button| fixture.tree().name_of(button.node) == Some("Panel Menu") && button.rect.left() > last.right())
        .min_by(|a, b| a.rect.left().total_cmp(&b.rect.left()))
        .expect("the group's panel menu button");
    let room = [Pos2::new(last.right() + 8.0, last.center().y), Pos2::new(button.rect.left() - 8.0, last.center().y)];
    assert!(room[0].x < room[1].x, "the tab row has empty room: {room:?}");
    room
}

/// A right click on the empty room right of the last tab opens the shown tab's menu, whose rows act on the shown panel
/// (storytold/photocraft#27814).
#[trial]
fn a_right_click_on_the_empty_tab_row_opens_the_shown_tab_s_menu() {
    for at in 0..2 {
        let (mut fixture, workspace, _flyout, _events) = bed(option_on(), Specs::default(), false, false);
        let empty = empty_room(&fixture)[at];
        right_click(&mut fixture, empty);
        assert!(fixture.by_label(HOST_ROW).is_some(), "the tab menu opens at {empty:?}");
        let close = fixture.by_label("Close").expect("the tab menu's Close row");
        fixture.click(&close).idle(3);
        let mut panels: Vec<usize> = workspace.borrow().layout().panels().into_iter().copied().collect();
        panels.sort_unstable();
        assert_eq!(panels, vec![1, 2], "Close closes the shown panel");
    }
}

/// A right click on the tab of a panel behind the shown one opens that panel's menu, without Minimize, and changes
/// nothing: the shown panel stays in front and a minimized group stays minimized. Its Close row closes the
/// right-clicked panel only (storytold/photocraft#27813).
#[trial]
fn a_right_click_on_a_tab_behind_keeps_the_shown_panel() {
    for minimized in [false, true] {
        let mut group = Group::new(vec![0, 1, 3], 0);
        group.minimized = minimized;
        let dock = Node::dock(DockEdge::Start, vec![Column::new(vec![group])]);
        let root = Node::split(Axis::X, SplitSize::FixedFirst(EXPANDED_COLUMN), dock, Node::tabs(vec![2], 0));
        let (mut fixture, workspace, _flyout, _events) = bed_over(option_on(), Specs::default(), Layout::new(Some(root), Vec::new()), false);
        let group = || {
            let held = workspace.borrow();
            let place = held.layout().place(&0).expect("the shown panel stays docked");
            held.layout().group(&place).expect("its group").clone()
        };
        let before = group();
        let tab = fixture.by_label("Panel 1").expect("the group's second tab");
        right_click(&mut fixture, tab.center());
        let shown: Vec<_> = fixture.tree().keys().into_iter().filter_map(|key| fixture.tree().name_of(key)).collect();
        assert!(fixture.by_label(HOST_ROW).is_some(), "the clicked tab's menu opens, minimized: {minimized}; on the screen: {shown:?}");
        let names = ["Close", "Close Tab Group", "Collapse to Icons", "Auto-Collapse Iconic Panels", HOST_ROW];
        assert_top_to_bottom(&menu_order(&fixture, &names), &names);
        assert!(fixture.by_label("Minimize").is_none(), "only the shown panel's tab offers Minimize");
        assert_eq!(group(), before, "the right click leaves the group as it was, minimized: {minimized}");
        let close = fixture.by_label("Close").expect("the tab menu's Close row");
        fixture.click(&close).idle(3);
        let after = group();
        assert_eq!(
            (after.panels.as_slice(), after.active, after.minimized),
            ([0, 3].as_slice(), 0, minimized),
            "Close closes the clicked panel only"
        );
    }
}

/// A host that versions its panels and holds panel 1 open while `held`: it greys that panel's Close and counts the
/// answer in the panel's version.
struct Holding {
    held: Rc<Cell<bool>>,
}

impl DockPanels<usize> for Holding {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn content(&self, panel: &usize) -> Option<u64> {
        Some(u64::from(*panel == 1 && self.held.get()))
    }

    fn dock_command_enabled(&self, panel: &usize, command: DockCommands) -> bool {
        !(*panel == 1 && command == DockCommands::ClosePanel && self.held.get())
    }
}

/// The open menu of a tab behind shows the host's hold on its panel as it is now, though no input reaches the menu or
/// its group: the views over them key on that panel's version too. In a dock column, in a row under the canvas and in the
/// flyout of an iconic column.
#[trial]
fn the_menu_of_a_tab_behind_follows_the_hold_on_its_panel() {
    let column = || Node::dock(DockEdge::Start, vec![Column::new(vec![Group::new(vec![0, 1], 0)])]);
    let docked = Node::split(Axis::X, SplitSize::FixedFirst(EXPANDED_COLUMN), column(), Node::tabs(vec![CANVAS], 0));
    let under = Node::split(Axis::Y, SplitSize::Ratio(0.5), Node::tabs(vec![CANVAS], 0), Node::tabs(vec![0, 1], 0));
    let mut iconic = Column::new(vec![Group::new(vec![0, 1], 0)]);
    iconic.iconic = true;
    let collapsed = Node::dock(DockEdge::Start, vec![iconic]);
    let collapsed = Node::split(Axis::X, SplitSize::FixedFirst(ICONIC_COLUMN), collapsed, Node::tabs(vec![CANVAS], 0));
    for (root, in_flyout) in [(docked, false), (under, false), (collapsed, true)] {
        let held = Rc::new(Cell::new(false));
        let shown = Rc::clone(&held);
        let specs = Tracked::new(Specs::default());
        let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
        let mut flyout = None;
        let mut fixture = Fixture::new(move |ui| {
            let mut current = workspace.borrow().clone();
            let mut panels = Holding { held: Rc::clone(&shown) };
            DockArea::new("Dock", Bind::bound(&mut current), &specs, &mut panels, option_on()).flyout(Bind::bound(&mut flyout)).show(ui);
            *workspace.borrow_mut() = current;
        });
        fixture.room(Vec2::new(1200.0, 600.0)).settle();
        if in_flyout {
            let icon = fixture.by_label("Panel 0").expect("the collapsed column's icon");
            fixture.click(&icon).idle(3);
        }
        let tabs = fixture.by_role(Role::TAB);
        let tab = tabs.into_iter().find(|tab| fixture.tree().name_of(tab.node) == Some("Panel 1")).expect("the group's second tab");
        right_click(&mut fixture, tab.center());
        // Away from the menu and its group, over the canvas.
        fixture.frame(vec![pointer::moved(Pos2::new(1100.0, 100.0))]);
        fixture.idle(3);
        for hold in [true, false] {
            held.set(hold);
            fixture.idle(3);
            let close = fixture.by_label("Close").expect("the tab menu stays open");
            assert_eq!(fixture.tree().is_disabled_key(close.node), hold, "Close follows the hold on the panel behind, held: {hold}");
        }
    }
}

/// The tab menu Shift+F10 opens on the focused tab is that tab's, though the arrows moved the keyboard to it without
/// showing it: its Close row closes the focused panel, and the panel shown before stays.
#[trial]
fn the_keyboard_s_tab_menu_is_the_focused_tab_s() {
    let (mut fixture, workspace, _flyout, _events) = bed(option_on(), Specs::default(), false, false);
    let focused_name = |fixture: &Fixture| fixture.tree().name_of(fixture.tree().focused_key()).map(str::to_owned);
    for _ in 0..12 {
        if focused_name(&fixture).as_deref() == Some("Panel 0") {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE).idle(1);
    }
    assert_eq!(focused_name(&fixture).as_deref(), Some("Panel 0"), "Tab reaches the docked group's shown tab");
    fixture.key(Key::ArrowRight, Modifiers::NONE).idle(1);
    assert_eq!(focused_name(&fixture).as_deref(), Some("Panel 1"), "the arrow moves the keyboard to the second tab");
    fixture.key(Key::F10, Modifiers::SHIFT).idle(3);
    let close = fixture.by_label("Close").expect("the tab menu's Close row");
    fixture.click(&close).idle(3);
    let mut panels: Vec<usize> = workspace.borrow().layout().panels().into_iter().copied().collect();
    panels.sort_unstable();
    assert_eq!(panels, vec![0, 2], "Close closes the focused panel and keeps the one that was shown");
}

/// The panel menu button keeps the full group menu with the option on: Float is there, and the host's tab rows
/// are not.
#[trial]
fn the_panel_menu_button_keeps_the_group_menu() {
    let (mut fixture, _workspace, _flyout, _events) = bed(option_on(), Specs::default(), false, false);
    let buttons: Vec<_> =
        fixture.by_role(craft_ui::contract::Role::BUTTON).into_iter().filter(|b| fixture.tree().name_of(b.node) == Some("Panel Menu")).collect();
    assert!(!buttons.is_empty(), "the group shows its panel menu button");
    fixture.click(&buttons[0]).idle(2);
    let float = fixture.by_label("Float").expect("the group menu keeps Float");
    assert_eq!(float.center().y, menu_order(&fixture, &["Float"])[0]);
    assert!(fixture.by_label("Close Tab Group").is_some(), "the group menu keeps its own rows");
    assert!(fixture.by_label(HOST_ROW).is_none(), "the host's tab rows stay in the tab menu");
}

/// The option covers docked groups only: the tab of a framed group keeps today's group menu, and without
/// `group_order_items` the tab menu leaves out Minimize.
#[trial]
fn framed_tabs_and_hosts_without_group_order_items_keep_today_s_rows() {
    let (mut fixture, _workspace, _flyout, _events) = bed(option_on(), Specs::default(), false, false);
    let framed = fixture.by_label("Panel 2").expect("the framed group's tab");
    right_click(&mut fixture, framed.center());
    assert!(fixture.by_label("Float").is_some(), "a framed tab keeps today's group menu");
    assert!(fixture.by_label(HOST_ROW).is_none(), "and no tab menu of its own");
    drop(fixture);
    let (mut fixture, _workspace, _flyout, _events) = bed(DockConfig::default().tab_context_menu(true), Specs::default(), false, false);
    let tab = fixture.by_label("Panel 0").expect("the docked group's tab");
    right_click(&mut fixture, tab.center());
    let names = ["Close", "Close Tab Group", "Collapse to Icons", "Auto-Collapse Iconic Panels", HOST_ROW];
    assert_top_to_bottom(&menu_order(&fixture, &names), &names);
    assert!(fixture.by_label("Minimize").is_none(), "Minimize stays with the group-order rows the host turned off");
}

/// A group in a row under the canvas is in no column: its tab opens the short menu without Collapse to Icons, and with
/// Minimize greyed, as the row has no minimized state. A group beside the canvas keeps the group menu
/// (storytold/photocraft#28301).
#[trial]
fn a_tab_under_the_canvas_opens_the_tab_menu_without_collapse_to_icons() {
    let bed = |axis| {
        let root = Node::split(axis, SplitSize::Ratio(0.6), Node::tabs(vec![CANVAS], 0), Node::tabs(vec![0, 1], 0));
        bed_over(option_on(), Specs::default(), Layout::new(Some(root), Vec::new()), false).0
    };
    let mut fixture = bed(Axis::Y);
    let tab = fixture.by_label("Panel 0").expect("the row's front tab");
    right_click(&mut fixture, tab.center());
    let names = ["Close", "Close Tab Group", "Minimize", "Auto-Collapse Iconic Panels", HOST_ROW];
    assert_top_to_bottom(&menu_order(&fixture, &names), &names);
    for gone in ["Collapse to Icons", "Float", "Float Tab Group", "Move Panel To"] {
        assert!(fixture.by_label(gone).is_none(), "{gone} is not in the menu of a row under the canvas");
    }
    let minimize = fixture.by_label("Minimize").expect("the Minimize row");
    assert!(fixture.tree().is_disabled_key(minimize.node), "a row under the canvas cannot minimize");
    drop(fixture);
    let mut fixture = bed(Axis::X);
    let tab = fixture.by_label("Panel 0").expect("the front tab beside the canvas");
    right_click(&mut fixture, tab.center());
    assert!(fixture.by_label("Float").is_some(), "a group beside the canvas keeps the group menu");
    assert!(fixture.by_label(HOST_ROW).is_none(), "and has no tab menu of its own");
}

/// With the option off, today's behaviour stands: a right click on a docked tab opens the group menu with Float.
#[trial]
fn without_the_option_a_tab_right_click_still_opens_the_group_menu() {
    let (mut fixture, _workspace, _flyout, _events) = bed(DockConfig::default().group_order_items(true), Specs::default(), false, false);
    for empty in empty_room(&fixture) {
        right_click(&mut fixture, empty);
        assert!(fixture.by_label("Close Tab Group").is_none(), "the empty tab row opens no menu at {empty:?}");
    }
    let tab = fixture.by_label("Panel 0").expect("the docked group's tab");
    right_click(&mut fixture, tab.center());
    assert!(fixture.by_label("Float").is_some(), "today's tab right click opens the group menu");
    assert!(fixture.by_label("Move Panel To").is_some(), "with its Move Panel To row");
    assert!(fixture.by_label(HOST_ROW).is_none(), "and not the host's tab rows");
}

/// A panel that may not close shows its tab menu's Close rows greyed.
#[trial]
fn the_close_rows_grey_for_a_panel_that_may_not_close() {
    let (mut fixture, _workspace, _flyout, _events) = bed(option_on(), Specs { uncloseable: Some(0), ..Specs::default() }, false, false);
    let tab = fixture.by_label("Panel 0").expect("the docked group's tab");
    right_click(&mut fixture, tab.center());
    let close = fixture.by_label("Close").expect("the tab menu shows Close");
    assert!(fixture.tree().is_disabled_key(close.node), "Close greys for a panel that may not close");
}

/// A host that hides the dock's Close row through `show_dock_menu_command` hides it in the tab menu too, as in the
/// group menu, and Close Tab Group stays.
#[trial]
fn a_host_that_hides_close_hides_it_in_the_tab_menu() {
    let (mut fixture, workspace, _flyout, _events) = bed(option_on(), Specs { host_hides_close: true, ..Specs::default() }, false, false);
    let tab = fixture.by_label("Panel 0").expect("the docked group's tab");
    right_click(&mut fixture, tab.center());
    assert!(fixture.by_label(HOST_ROW).is_some(), "the tab menu opened");
    assert!(fixture.by_label("Close").is_none(), "the host's hidden Close row stays out of the tab menu");
    assert!(fixture.by_label("Close Tab Group").is_some(), "Close Tab Group does not follow the Close row's hook");
    assert_eq!(workspace.borrow().layout().panels().len(), 3, "and nothing closed");
}

/// Show All Menu Items in a collapsed column's icon menu, docked or a floating window's, shows the host's hidden tab
/// row, and the menu's next opening hides it again.
#[trial]
fn show_all_menu_items_in_an_icon_menu_shows_the_hidden_tab_row() {
    let mut window = Floating::single(1, vec![3], 0, Rect::from_min_size(Pos2::new(300.0, 120.0), Vec2::new(320.0, 220.0)));
    window.column.iconic = true;
    let floating = Layout::new(Some(Node::tabs(vec![2], 0)), vec![window]);
    let specs = || Specs { hidden_tab_row: true, ..Specs::default() };
    for (mut fixture, name) in [(bed(option_on(), specs(), true, false).0, "Panel 0"), (bed_over(option_on(), specs(), floating, false).0, "Panel 3")]
    {
        let icons = fixture.by_role(Role::BUTTON);
        let at = icons.into_iter().find(|icon| fixture.tree().name_of(icon.node) == Some(name)).expect("the column's icon").center();
        right_click(&mut fixture, at);
        assert!(fixture.by_label(HIDDEN_ROW).is_none(), "the hidden row is left out of the menu of {name}");
        let show_all = fixture.by_label("Show All Menu Items").expect("a menu with a hidden row ends with Show All Menu Items");
        fixture.click(&show_all).idle(3);
        assert!(fixture.by_label(HIDDEN_ROW).is_some(), "Show All Menu Items shows the hidden row of {name}");
        assert!(fixture.by_label("Show All Menu Items").is_none(), "with every row shown, Show All Menu Items goes");
        fixture.click_at(Pos2::new(900.0, 500.0)).idle(3);
        assert!(fixture.by_label(HOST_ROW).is_none(), "a press outside closed the menu");
        right_click(&mut fixture, at);
        assert!(fixture.by_label(HOST_ROW).is_some(), "the menu opened again");
        assert!(fixture.by_label(HIDDEN_ROW).is_none(), "and hides the row again");
    }
}

/// A left click on an icon still opens its flyout with the option on.
#[trial]
fn a_left_click_on_an_icon_still_opens_its_flyout() {
    let (mut fixture, _workspace, flyout, _events) = bed(option_on(), Specs::default(), true, false);
    let icon = fixture.by_label("Panel 0").expect("the collapsed column's icon");
    fixture.click(&icon).idle(3);
    assert_eq!(*flyout.borrow(), Some(0), "the flyout still opens on a click");
}

/// With the option on, a right click on a docked column's icon shows the dock's icon menu with the host's tab rows
/// last: Close, Close Tab Group, Expand Panels, Auto-Collapse Iconic Panels, then the host's rows.
#[trial]
fn a_docked_icon_right_click_ends_with_the_host_s_tab_rows() {
    let (mut fixture, _workspace, _flyout, _events) = bed(option_on(), Specs::default(), true, false);
    let icon = fixture.by_label("Panel 0").expect("the collapsed column's icon");
    right_click(&mut fixture, icon.center());
    let names = ["Close", "Close Tab Group", "Expand Panels", "Auto-Collapse Iconic Panels", HOST_ROW];
    assert_top_to_bottom(&menu_order(&fixture, &names), &names);
}

/// With the option off, a docked column's icon menu keeps today's rows, without the host's tab rows.
#[trial]
fn without_the_option_an_icon_menu_has_no_host_tab_rows() {
    let (mut fixture, _workspace, _flyout, _events) = bed(DockConfig::default().group_order_items(true), Specs::default(), true, false);
    let icon = fixture.by_label("Panel 0").expect("the collapsed column's icon");
    right_click(&mut fixture, icon.center());
    assert!(fixture.by_label("Expand Panels").is_some(), "the icon menu opened");
    assert!(fixture.by_label(HOST_ROW).is_none(), "and holds no host tab rows");
}

/// A right click on the tab behind the shown one in an iconic column's flyout opens that tab's menu, without Collapse to
/// Icons, and the flyout keeps the panel it shows. Its Close row closes the clicked panel only, and a left click still
/// switches the flyout (storytold/photocraft#27825).
#[trial]
fn a_right_click_on_a_flyout_s_tab_behind_keeps_the_shown_panel() {
    let mut column = Column::new(vec![Group::new(vec![0, 1, 3], 0)]);
    column.iconic = true;
    let dock = Node::dock(DockEdge::Start, vec![column]);
    let root = Node::split(Axis::X, SplitSize::FixedFirst(ICONIC_COLUMN), dock, Node::tabs(vec![2], 0));
    let (mut fixture, workspace, flyout, _events) = bed_over(option_on(), Specs::default(), Layout::new(Some(root), Vec::new()), false);
    let icon = fixture.by_label("Panel 0").expect("the collapsed column's icon");
    fixture.click(&icon).idle(3);
    let tab = |fixture: &Fixture, name: &str| {
        let tabs = fixture.by_role(Role::TAB);
        tabs.into_iter().find(|tab| fixture.tree().name_of(tab.node) == Some(name)).expect("the flyout shows the group's tabs")
    };
    let before = workspace.borrow().layout().clone();
    // The flyout's shown tab has no tab menu, so the empty room right of the last tab opens none.
    let last = tab(&fixture, "Panel 3").rect;
    right_click(&mut fixture, Pos2::new(last.right() + 8.0, last.center().y));
    assert!(fixture.by_label("Close").is_none(), "the flyout's empty tab row has no menu");
    let behind = tab(&fixture, "Panel 1").center();
    right_click(&mut fixture, behind);
    let names = ["Close", "Close Tab Group", "Auto-Collapse Iconic Panels", HOST_ROW];
    assert_top_to_bottom(&menu_order(&fixture, &names), &names);
    for gone in ["Minimize", "Collapse to Icons", "Expand Panels", "Float"] {
        assert!(fixture.by_label(gone).is_none(), "{gone} is not in the menu");
    }
    assert_eq!(*flyout.borrow(), Some(0), "the flyout stays on the panel it showed");
    assert_eq!(workspace.borrow().layout(), &before, "and the right click changes no layout");
    let close = fixture.by_label("Close").expect("the tab menu's Close row");
    fixture.click(&close).idle(3);
    assert_eq!(*flyout.borrow(), Some(0), "the shown panel stays open");
    let panels: Vec<usize> = workspace.borrow().layout().panels().into_iter().copied().collect();
    assert!(!panels.contains(&1) && panels.contains(&0) && panels.contains(&3), "Close closes the clicked panel only: {panels:?}");
    let other = tab(&fixture, "Panel 3");
    fixture.click(&other).idle(3);
    assert_eq!(*flyout.borrow(), Some(3), "a left click still switches the flyout");
}

/// A floating window's tab and icon open the menus a docked column's do, and the rows act on that window
/// (storytold/photocraft#27828).
#[trial]
fn a_floating_window_s_tab_and_icon_open_the_docked_menus() {
    let window = Floating::single(1, vec![3], 0, Rect::from_min_size(Pos2::new(300.0, 120.0), Vec2::new(320.0, 220.0)));
    let layout = Layout::new(Some(Node::tabs(vec![2], 0)), vec![window]);
    let (mut fixture, workspace, _flyout, _events) = bed_over(option_on(), Specs::default(), layout, false);
    let column = || workspace.borrow().layout().floating[0].column.clone();
    let tab = |fixture: &Fixture| {
        let tabs = fixture.by_role(Role::TAB);
        tabs.into_iter().find(|tab| fixture.tree().name_of(tab.node) == Some("Panel 3")).expect("the window shows its tab").center()
    };
    let at = tab(&fixture);
    right_click(&mut fixture, at);
    let names = ["Close", "Close Tab Group", "Minimize", "Collapse to Icons", "Auto-Collapse Iconic Panels", HOST_ROW];
    assert_top_to_bottom(&menu_order(&fixture, &names), &names);
    assert!(fixture.by_label("Dock Panel").is_none(), "the group menu's rows stay out of the tab menu");
    let minimize = fixture.by_label("Minimize").expect("the Minimize row");
    fixture.click(&minimize).idle(3);
    assert!(column().groups[0].minimized, "Minimize minimizes the window's group");
    let at = tab(&fixture);
    right_click(&mut fixture, at);
    let collapse = fixture.by_label("Collapse to Icons").expect("the Collapse to Icons row");
    fixture.click(&collapse).idle(3);
    assert!(column().iconic, "Collapse to Icons collapses the window's column");
    let icons = fixture.by_role(Role::BUTTON);
    let icon = icons.into_iter().find(|icon| fixture.tree().name_of(icon.node) == Some("Panel 3")).expect("the window's icon");
    right_click(&mut fixture, icon.center());
    let names = ["Close", "Close Tab Group", "Expand Panels", "Auto-Collapse Iconic Panels", HOST_ROW];
    assert_top_to_bottom(&menu_order(&fixture, &names), &names);
}

/// A right click on a tab behind the shown one in a floating window opens that tab's menu, without Minimize, and the
/// window keeps the panel it shows.
#[trial]
fn a_right_click_on_a_floating_window_s_tab_behind_keeps_the_shown_panel() {
    let window = Floating::single(1, vec![3, 1], 0, Rect::from_min_size(Pos2::new(300.0, 120.0), Vec2::new(320.0, 220.0)));
    let layout = Layout::new(Some(Node::tabs(vec![2], 0)), vec![window]);
    let (mut fixture, workspace, _flyout, _events) = bed_over(option_on(), Specs::default(), layout, false);
    let tabs = fixture.by_role(Role::TAB);
    let behind = tabs.into_iter().find(|tab| fixture.tree().name_of(tab.node) == Some("Panel 1")).expect("the window's second tab").center();
    right_click(&mut fixture, behind);
    assert_eq!(workspace.borrow().layout().floating[0].column.groups[0].active, 0, "the window keeps the panel it shows");
    let names = ["Close", "Close Tab Group", "Collapse to Icons", "Auto-Collapse Iconic Panels", HOST_ROW];
    assert_top_to_bottom(&menu_order(&fixture, &names), &names);
    assert!(fixture.by_label("Minimize").is_none(), "the menu of a tab behind has no Minimize row");
}

/// The gate that gives a tab menu only to the tabs of a column leaves two places alone: the shown tab of a group in
/// an iconic column's flyout and the tab of an accordion section still open the group menu, with Float there and no
/// host `tab_rows` row.
#[trial]
fn a_flyout_tab_and_an_accordion_section_keep_the_group_menu() {
    // The tab inside an iconic column's flyout: the panel is docked, so only the flyout itself keeps the group menu.
    let (mut fixture, _workspace, flyout, _events) = bed(option_on(), Specs::default(), true, false);
    let icon = fixture.by_label("Panel 0").expect("the collapsed column's icon");
    fixture.click(&icon).idle(3);
    assert_eq!(*flyout.borrow(), Some(0), "the click opened the flyout");
    let tab = fixture
        .by_role(Role::TAB)
        .into_iter()
        .find(|tab| fixture.tree().name_of(tab.node) == Some("Panel 0"))
        .expect("the flyout shows the group's shown tab");
    right_click(&mut fixture, tab.center());
    assert!(fixture.by_label("Float").is_some(), "the flyout's shown tab keeps today's group menu");
    assert!(fixture.by_label(HOST_ROW).is_none(), "and no tab menu of its own");
    drop(fixture);
    // An accordion section: a `Stack` node of the docked tree, not a group of a dock column.
    let accordion = Node::split(
        Axis::X,
        SplitSize::FixedFirst(EXPANDED_COLUMN),
        Node::stack(vec![StackEntry::new(0), StackEntry::new(1)]),
        Node::tabs(vec![2], 0),
    );
    let (mut fixture, _workspace, _flyout, _events) = bed_over(option_on(), Specs::default(), Layout::new(Some(accordion), Vec::new()), false);
    let section = fixture
        .by_role(Role::TAB)
        .into_iter()
        .find(|tab| fixture.tree().name_of(tab.node) == Some("Panel 1"))
        .expect("the second section shows its tab");
    right_click(&mut fixture, section.center());
    assert!(fixture.by_label("Float").is_some(), "an accordion section keeps today's group menu");
    assert!(fixture.by_label(HOST_ROW).is_none(), "and no tab menu of its own");
}

/// The Auto-Collapse Iconic Panels row of the tab menu is checked from the dock's setting, and running it reports
/// the host's toggle event.
#[trial]
fn the_auto_collapse_row_follows_the_setting_and_reports_the_event() {
    let (mut fixture, _workspace, _flyout, events) = bed(option_on(), Specs::default(), false, true);
    let tab = fixture.by_label("Panel 0").expect("the docked group's tab");
    right_click(&mut fixture, tab.center());
    let auto = fixture.by_label("Auto-Collapse Iconic Panels").expect("the Auto-Collapse row");
    assert_eq!(fixture.tree().toggled_of(auto.node), Some(Mixed::Same(true)), "the row is checked from the setting");
    fixture.click(&auto).idle(3);
    assert_eq!(*events.borrow(), vec![DockEvent::ToggleAutoCollapse], "the row reports the host's event");
}

/// With the option on, the menu of a docked column's bar ends with the host's tab rows and names its first row as the
/// tab and icon menus do; that row still collapses or expands the column. With the option off it keeps its own two rows
/// (storytold/photocraft#27817).
#[trial]
fn a_column_bar_s_menu_ends_with_the_host_s_tab_rows() {
    let collapsed = |workspace: &Held| {
        matches!(&workspace.borrow().layout().root, Some(Node::Split { first, .. })
        if matches!(&**first, Node::Dock { columns, .. } if columns[0].iconic))
    };
    let open_menu = |fixture: &mut Fixture| {
        let bar = fixture.by_label("Move panel column").expect("the column's bar");
        right_click(fixture, bar.center());
        fixture.by_role(Role::MENU_ITEM).into_iter().filter_map(|row| fixture.tree().name_of(row.node).map(str::to_owned)).collect::<Vec<_>>()
    };
    for (iconic, first) in [(false, "Collapse to Icons"), (true, "Expand Panels")] {
        let (mut fixture, workspace, _flyout, _events) = bed(option_on(), Specs::default(), iconic, false);
        assert_eq!(open_menu(&mut fixture), [first, "Auto-Collapse Iconic Panels", HOST_ROW]);
        let row = fixture.by_label(first).expect("the menu's first row");
        fixture.click(&row).idle(3);
        assert_eq!(collapsed(&workspace), !iconic, "{first} acts on the column");

        let (mut fixture, ..) = bed(DockConfig::default(), Specs::default(), iconic, false);
        let rows = open_menu(&mut fixture);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(!rows.iter().any(|row| row == first || row == HOST_ROW), "the bar keeps its own menu without the option: {rows:?}");
    }
}

/// A right click on the grip of any group of a docked icon column opens the menu of the column's bar, and its first row
/// expands the whole column, not only the grip's group (storytold/photocraft#27822).
#[trial]
fn a_group_s_grip_opens_the_menu_of_its_icon_column() {
    let mut member = Column::new(vec![Group::new(vec![0], 0), Group::new(vec![1], 0)]);
    member.iconic = true;
    let dock = Node::dock(DockEdge::Start, vec![member]);
    let root = Node::split(Axis::X, SplitSize::FixedFirst(ICONIC_COLUMN), dock, Node::tabs(vec![2], 0));
    let (mut fixture, workspace, ..) = bed_over(option_on(), Specs::default(), Layout::new(Some(root), Vec::new()), false);
    let rows = |fixture: &Fixture| {
        let items = fixture.by_role(Role::MENU_ITEM).into_iter();
        items.filter_map(|row| fixture.tree().name_of(row.node).map(str::to_owned)).collect::<Vec<_>>()
    };
    let bar = fixture.by_label("Move panel column").expect("the column's bar").center();
    let mut grips: Vec<Rect> = fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .filter(|part| fixture.tree().name_of(part.node) == Some("Move tab group"))
        .map(|part| part.rect)
        // The group beside the column has a grip too.
        .filter(|grip| grip.center().x < ICONIC_COLUMN)
        .collect();
    grips.sort_by(|a, b| a.top().total_cmp(&b.top()));
    assert_eq!(grips.len(), 2, "every group has a grip");
    let upper = grips[0];
    right_click(&mut fixture, bar);
    let expected = rows(&fixture);
    assert!(expected.iter().any(|row| row == HOST_ROW), "the bar's menu is open: {expected:?}");
    // The menu's first row lies right under the grip the menu was opened at.
    let first_row = |fixture: &Fixture| fixture.by_label("Expand Panels").expect("the menu's first row").rect;
    let hangs_from = |fixture: &Fixture, grip: Rect| {
        let row = first_row(fixture);
        let below = row.top() - grip.bottom();
        assert!((0.0..row.height()).contains(&below) && row.x_range().intersects(grip.x_range()), "{row:?} hangs from {grip:?}");
    };
    for grip in grips {
        fixture.key(Key::Escape, Modifiers::NONE).idle(3);
        assert!(rows(&fixture).is_empty(), "the menu closed");
        right_click(&mut fixture, grip.center());
        assert_eq!(rows(&fixture), expected);
        hangs_from(&fixture, grip);
    }
    // A right click on another grip moves the open menu there.
    right_click(&mut fixture, upper.center());
    assert_eq!(rows(&fixture), expected);
    hangs_from(&fixture, upper);
    // The bar's own menu is back at the bar afterwards, not at the last grip.
    let at_grip = first_row(&fixture).top();
    fixture.key(Key::Escape, Modifiers::NONE).idle(3);
    right_click(&mut fixture, bar);
    assert_eq!(rows(&fixture), expected);
    assert!(first_row(&fixture).top() < at_grip, "the bar's menu opens at the bar");
    fixture.key(Key::Escape, Modifiers::NONE).idle(3);
    right_click(&mut fixture, upper.center());
    let expand = fixture.by_label("Expand Panels").expect("the menu's first row");
    fixture.click(&expand).idle(3);
    let workspace = workspace.borrow();
    let Some(Node::Split { first, .. }) = &workspace.layout().root else { panic!("the split is still there") };
    assert!(matches!(&**first, Node::Dock { columns, .. } if !columns[0].iconic && columns[0].groups.len() == 2), "the whole column expanded");
}

/// A host whose tab rows are a Close of its own and a row the user hid, and which holds its closing commands while
/// `held` is on.
struct ClosesAndHides {
    held: Rc<Cell<bool>>,
}

impl DockPanels<usize> for ClosesAndHides {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn tab_rows(&mut self, _: &usize) -> Vec<PanelRow> {
        let hidden = PanelRow::Submenu(Label::from(HOST_ROW), Vec::new());
        vec![
            PanelRow::Separator,
            PanelRow::Item(Entry::new(GroupItem::ClosePanel, Label::from("Host Close"))),
            PanelRow::Item(Entry::new(GroupItem::AutoCollapse, Label::from("Host Auto"))),
            PanelRow::Hidden(Box::new(hidden)),
        ]
    }

    fn dock_command_enabled(&self, _: &usize, command: DockCommands) -> bool {
        !(self.held.get() && matches!(command, DockCommands::ClosePanel | DockCommands::AutoCollapse))
    }
}

/// In the menu of a column's bar, Show All Menu Items shows the host's hidden rows until the menu closes, and a dock row
/// of the host's obeys the host's hold on the first panel, as in the tab menu.
#[trial]
fn a_column_bar_s_host_rows_can_be_revealed_and_obey_the_host_s_hold() {
    const SHOW_ALL: &str = "Show All Menu Items";
    for held in [false, true] {
        let column = Column::new(vec![Group::new(vec![0, 1], 0)]);
        let dock = Node::dock(DockEdge::Start, vec![column]);
        let root = Node::split(Axis::X, SplitSize::FixedFirst(EXPANDED_COLUMN), dock, Node::tabs(vec![2], 0));
        let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
        let events = Rc::new(RefCell::new(Vec::new()));
        let (shared, specs, taken) = (Rc::clone(&workspace), Tracked::new(Specs::default()), Rc::clone(&events));
        let hold = Rc::new(Cell::new(false));
        let asked = Rc::clone(&hold);
        let mut fixture = Fixture::new(move |ui| {
            let mut shown = shared.borrow().clone();
            let out = DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut ClosesAndHides { held: Rc::clone(&asked) }, option_on()).show(ui);
            taken.borrow_mut().extend(out.events);
            *shared.borrow_mut() = shown;
        });
        fixture.room(Vec2::new(1200.0, 600.0)).settle();
        let bar = fixture.by_label("Move panel column").expect("the column's bar").center();

        right_click(&mut fixture, bar);
        assert!(fixture.by_label(HOST_ROW).is_none(), "the hidden row is left out");
        let show_all = fixture.by_label(SHOW_ALL).expect("the menu offers the hidden row");
        fixture.click(&show_all).idle(3);
        assert!(fixture.by_label(HOST_ROW).is_some(), "the open menu shows the hidden row");
        assert!(fixture.by_label(SHOW_ALL).is_none(), "with every row shown, Show All Menu Items goes");
        fixture.key(Key::Escape, Modifiers::NONE).idle(2);
        assert!(fixture.by_label("Host Close").is_none(), "Escape closed the menu");

        right_click(&mut fixture, bar);
        assert!(fixture.by_label(HOST_ROW).is_none(), "the next opening hides the row again");
        let row = |fixture: &Fixture, name: &str| fixture.by_label(name).expect(name).rect;
        let [collapse, auto, close] = ["Collapse to Icons", "Auto-Collapse Iconic Panels", "Host Close"].map(|name| row(&fixture, name));
        assert!(close.top() - auto.bottom() > auto.top() - collapse.bottom(), "the separator the host's rows start with shows");
        // A hold that starts while the menu is open.
        hold.set(held);
        let close = fixture.by_label("Host Close").expect("the host's Close row");
        fixture.click(&close).idle(3);
        let open = workspace.borrow().layout().panels().contains(&&0);
        assert_eq!(open, held, "the host's Close closes the first panel unless the host holds it");

        // The host's own Auto-Collapse row obeys the hold too, while the bar's own row of that name does not.
        hold.set(false);
        events.borrow_mut().clear();
        right_click(&mut fixture, bar);
        hold.set(held);
        let host_auto = fixture.by_label("Host Auto").expect("the host's Auto-Collapse row");
        fixture.click(&host_auto).idle(3);
        assert_eq!(events.borrow().contains(&DockEvent::ToggleAutoCollapse), !held, "the host's row obeys the hold");
        events.borrow_mut().clear();
        right_click(&mut fixture, bar);
        let own_auto = fixture.by_label("Auto-Collapse Iconic Panels").expect("the bar's own row");
        fixture.click(&own_auto).idle(3);
        assert!(events.borrow().contains(&DockEvent::ToggleAutoCollapse), "the bar's own row runs whatever the host holds");
    }
}

/// A host whose tab rows are dock commands, one of them in a submenu, and which holds Close on the panels in `held`.
struct Commands {
    held: Rc<RefCell<Vec<usize>>>,
}

impl DockPanels<usize> for Commands {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    // Versioned panels, so the columns replay: a command queued for the closed menu has to run them.
    fn content(&self, _: &usize) -> Option<u64> {
        Some(self.held.borrow().iter().map(|panel| 1 << panel).sum())
    }

    fn tab_rows(&mut self, _: &usize) -> Vec<PanelRow> {
        let float = PanelRow::Labelled(Label::from("Host Float"), CommandRef::from(DockCommands::FloatPanel));
        vec![
            PanelRow::Labelled(Label::from("Host Shut"), CommandRef::from(DockCommands::ClosePanel)),
            PanelRow::Submenu(Label::from("Host More"), vec![float]),
        ]
    }

    fn dock_command_enabled(&self, panel: &usize, command: DockCommands) -> bool {
        !(command == DockCommands::ClosePanel && self.held.borrow().contains(panel))
    }
}

/// A dock command among the host's rows of a column bar's menu reads and runs on the column's first panel, though the
/// focus is in another group: under the host's hold on that panel, not on the focused one.
#[trial]
fn a_column_bar_s_dock_command_rows_act_on_the_first_panel() {
    for iconic in [false, true] {
        let mut column = Column::new(vec![Group::new(vec![0, 1], 0)]);
        column.iconic = iconic;
        let width = if iconic { ICONIC_COLUMN } else { EXPANDED_COLUMN };
        let dock = Node::dock(DockEdge::Start, vec![column]);
        let root = Node::split(Axis::X, SplitSize::FixedFirst(width), dock, Node::tabs(vec![2, 3], 0));
        let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
        let held = Rc::new(RefCell::new(Vec::new()));
        let (shared, specs, asked) = (Rc::clone(&workspace), Tracked::new(Specs::default()), Rc::clone(&held));
        let mut fixture = Fixture::new(move |ui| {
            let mut shown = shared.borrow().clone();
            DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut Commands { held: Rc::clone(&asked) }, option_on()).show(ui);
            *shared.borrow_mut() = shown;
        });
        fixture.room(Vec2::new(1200.0, 600.0)).settle();
        let has = |panel: usize| workspace.borrow().layout().panels().contains(&&panel);
        let floats = |panel: usize| workspace.borrow().layout().floating.iter().any(|window| window.contains(&panel));
        let other = fixture.by_label("Panel 2").expect("the other group's tab");
        fixture.click(&other).idle(3);
        let bar = fixture.by_label("Move panel column").expect("the column's bar").center();
        let pick = |fixture: &mut Fixture, name: &str| {
            let row = fixture.by_label(name).expect(name);
            fixture.click(&row).idle(3);
        };

        // The first panel is held, the focused one is not: the row does nothing.
        held.borrow_mut().push(0);
        right_click(&mut fixture, bar);
        pick(&mut fixture, "Host Shut");
        assert!(has(0) && has(2), "a held first panel stays, and so does the focused one");
        fixture.key(Key::Escape, Modifiers::NONE).idle(2);

        // The focused panel is held, the first one is not: the row closes the first.
        *held.borrow_mut() = vec![2];
        right_click(&mut fixture, bar);
        pick(&mut fixture, "Host Shut");
        assert!(!has(0) && has(2), "the row closes the column's first panel");

        // A command in a submenu, on the panel that is first now.
        let bar = fixture.by_label("Move panel column").expect("the column's bar").center();
        right_click(&mut fixture, bar);
        pick(&mut fixture, "Host More");
        pick(&mut fixture, "Host Float");
        assert!(floats(1) && !floats(2), "the submenu's row floats the column's first panel");
    }
}

/// A dock command among the host's rows of an icon's menu reads and runs on that icon's panel, though the focus is in
/// another group and the panel is not its column's first: under the host's hold on that panel, not on the focused one
/// (storytold/craft-libs#12154).
#[trial]
fn an_icon_menu_s_dock_command_rows_act_on_the_icon_s_panel() {
    for floating in [false, true] {
        let mut column = Column::new(vec![Group::new(vec![0, 1, 4], 0)]);
        column.iconic = true;
        let others = Node::tabs(vec![2, 3], 0);
        let layout = if floating {
            let mut window = Floating::single(1, vec![0], 0, Rect::from_min_size(Pos2::new(700.0, 100.0), Vec2::new(320.0, 300.0)));
            window.column = column;
            Layout::new(Some(others), vec![window])
        } else {
            let dock = Node::dock(DockEdge::Start, vec![column]);
            Layout::new(Some(Node::split(Axis::X, SplitSize::FixedFirst(ICONIC_COLUMN), dock, others)), Vec::new())
        };
        let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout))));
        let held = Rc::new(RefCell::new(Vec::new()));
        let (shared, specs, asked) = (Rc::clone(&workspace), Tracked::new(Specs::default()), Rc::clone(&held));
        let mut fixture = Fixture::new(move |ui| {
            let mut shown = shared.borrow().clone();
            DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut Commands { held: Rc::clone(&asked) }, option_on()).show(ui);
            *shared.borrow_mut() = shown;
        });
        fixture.room(Vec2::new(1200.0, 600.0)).settle();
        let has = |panel: usize| workspace.borrow().layout().panels().contains(&&panel);
        let alone = |panel: usize| workspace.borrow().layout().floating.iter().any(|window| window.panels().eq([&panel]));
        let other = fixture.by_label("Panel 2").expect("the other group's tab");
        fixture.click(&other).idle(3);
        let open_menu = |fixture: &mut Fixture, icon: &str| {
            let icon = fixture.by_label(icon).expect(icon).center();
            right_click(fixture, icon);
        };
        let pick = |fixture: &mut Fixture, name: &str| {
            let row = fixture.by_label(name).expect(name);
            fixture.click(&row).idle(3);
        };

        // The icon's panel is held, the focused one is not: the row is greyed and does nothing.
        held.borrow_mut().push(1);
        open_menu(&mut fixture, "Panel 1");
        let greyed = |fixture: &Fixture| fixture.tree().is_disabled_key(fixture.by_label("Host Shut").expect("the host's row").node);
        assert!(greyed(&fixture), "floating={floating}: the row follows the hold on the icon's panel");
        pick(&mut fixture, "Host Shut");
        assert!((0..5).all(has), "floating={floating}: a held panel stays, and so does the focused one");
        fixture.key(Key::Escape, Modifiers::NONE).idle(2);

        // The focused panel is held, the icon's is not: the row closes the icon's.
        *held.borrow_mut() = vec![2];
        open_menu(&mut fixture, "Panel 1");
        assert!(!greyed(&fixture), "floating={floating}: the hold on the focused panel does not grey it");
        pick(&mut fixture, "Host Shut");
        assert!(!has(1), "floating={floating}: the row closes the icon's panel");
        assert!([0, 2, 3, 4].into_iter().all(has), "floating={floating}: and no other");

        // A command in a submenu, from another icon, while its panel shares the window.
        assert!(has(0) && has(4) && !alone(4), "floating={floating}: panel 4 is not alone yet");
        open_menu(&mut fixture, "Panel 4");
        pick(&mut fixture, "Host More");
        pick(&mut fixture, "Host Float");
        assert!(alone(4) && !alone(2), "floating={floating}: the submenu's row floats the icon's panel: {:?}", workspace.borrow().layout());

        // From the keyboard, on the focused icon.
        let on_icon = |fixture: &Fixture| fixture.focused_stop().and_then(|(_, part)| part).is_some_and(|part| part.key == PartKey::new("cell"));
        for _ in 0..12 {
            if !on_icon(&fixture) {
                fixture.key(Key::Tab, Modifiers::NONE).idle(1);
            }
        }
        assert!(on_icon(&fixture), "floating={floating}: Tab reaches the column's first icon");
        fixture.key(Key::F10, Modifiers::SHIFT).idle(2);
        fixture.key(Key::End, Modifiers::NONE).idle(1).key(Key::ArrowUp, Modifiers::NONE).idle(1);
        fixture.key(Key::Enter, Modifiers::NONE).idle(3);
        assert!(!has(0) && [2, 3, 4].into_iter().all(has), "floating={floating}: Enter closes the focused icon's panel only");
    }
}

/// An open icon menu follows a change of the version of its panel, which its group shows behind another tab, though
/// nothing else changes: the row greys as the host starts to hold the command on that panel. It does in a collapsed column,
/// docked or floating, and in the rail beside an expanded one.
#[trial]
fn an_open_icon_menu_follows_the_version_of_a_panel_behind() {
    for (floating, rail) in [(false, false), (true, false), (false, true)] {
        let mut column = Column::new(vec![Group::new(vec![0, 1], 0)]);
        column.iconic = !rail;
        let others = Node::tabs(vec![2, 3], 0);
        let layout = if floating {
            let mut window = Floating::single(1, vec![0], 0, Rect::from_min_size(Pos2::new(700.0, 100.0), Vec2::new(320.0, 300.0)));
            window.column = column;
            Layout::new(Some(others), vec![window])
        } else {
            let dock = Node::dock(DockEdge::Start, vec![column]);
            let width = if rail { 300.0 } else { ICONIC_COLUMN };
            Layout::new(Some(Node::split(Axis::X, SplitSize::FixedFirst(width), dock, others)), Vec::new())
        };
        let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout))));
        let held = Rc::new(RefCell::new(Vec::new()));
        let (shared, specs, asked) = (Rc::clone(&workspace), Tracked::new(Specs::default()), Rc::clone(&held));
        let mut fixture = Fixture::new(move |ui| {
            let config = if rail { option_on().iconic_mode(IconicMode::Rail) } else { option_on() };
            let mut shown = shared.borrow().clone();
            let mut host = Behind(Commands { held: Rc::clone(&asked) });
            DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut host, config).show(ui);
            *shared.borrow_mut() = shown;
        });
        fixture.room(Vec2::new(1200.0, 600.0)).settle();
        // From the keyboard: a right click on a rail's icon brings its panel to the front.
        let on_icon = |fixture: &Fixture| {
            fixture.focused_stop().and_then(|(_, part)| part).is_some_and(|part| part.key == PartKey::new("cell") && part.index == Some(1))
        };
        for _ in 0..12 {
            if !on_icon(&fixture) {
                fixture.key(Key::Tab, Modifiers::NONE).idle(1);
            }
        }
        assert!(on_icon(&fixture), "floating={floating}, rail={rail}: Tab reaches the icon of the panel behind");
        fixture.key(Key::F10, Modifiers::SHIFT).settle();
        let behind = {
            let workspace = workspace.borrow();
            let layout = workspace.layout();
            layout.place(&1).and_then(|place| layout.group(&place)).is_some_and(|group| group.active_panel() == Some(&0))
        };
        assert!(behind, "floating={floating}, rail={rail}: the menu's panel stays behind the shown one");
        let greyed = |fixture: &Fixture| fixture.tree().is_disabled_key(fixture.by_label("Host Shut").expect("the host's row").node);
        assert!(!greyed(&fixture), "floating={floating}, rail={rail}: the host holds nothing yet");
        held.borrow_mut().push(1);
        fixture.idle(3);
        assert!(greyed(&fixture), "floating={floating}, rail={rail}: the open menu's row follows the hold on its panel");
    }
}

/// [`Commands`] with a version of its own for each panel: it changes only for the panel a hold changes.
struct Behind(Commands);

impl DockPanels<usize> for Behind {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn content(&self, panel: &usize) -> Option<u64> {
        Some(u64::from(self.0.held.borrow().contains(panel)))
    }

    fn tab_rows(&mut self, panel: &usize) -> Vec<PanelRow> {
        self.0.tab_rows(panel)
    }

    fn dock_command_enabled(&self, panel: &usize, command: DockCommands) -> bool {
        self.0.dock_command_enabled(panel, command)
    }
}
