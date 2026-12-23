//! A group's panel menu: its button is the group's own part, its menu a popup of the group, and its command rows reach
//! that group's command scope.

use craft_behavior::Axis;
use craft_behavior::Mixed;
use craft_behavior::PartKey;
use craft_behavior::dock::{Action, Column, DockEdge, Group, Layout, Node, SplitSize, Workspace};
use craft_ui::contract::{Bind, BodyCx, PlainData, Role, ShowContainer as _, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, HidePanels, PanelKey, PanelSpec, PanelSpecs, WindowMenuRows};
use craft_ui::menu::{Menu, PanelRow};
use craft_ui::patterns::dock::DockArea;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Event, Key, Modifiers, PointerButton, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

/// Panels named by number.
#[derive(PlainData)]
struct Specs;

impl PanelSpecs<usize> for Specs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        PanelSpec::new(format!("Panel {panel}"))
    }
}

struct Panels;

impl DockPanels<usize> for Panels {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    /// A host row, so each group shows its panel menu button.
    fn panel_rows(&mut self, _: &usize) -> Vec<PanelRow> {
        vec![PanelRow::Separator]
    }
}

/// A host with no rows of its own.
struct Bare;

impl DockPanels<usize> for Bare {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}
}

/// The panel menu buttons a dock of two groups shows with `config`, for a host that gives no rows.
fn menu_buttons(config: DockConfig) -> (Fixture, Vec<Target>) {
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![0, 1], 0), Node::tabs(vec![2, 3], 0));
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let specs = Tracked::new(Specs);
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut Bare, config.clone()).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    let buttons = fixture.by_role(Role::BUTTON).into_iter().filter(|button| fixture.tree().name_of(button.node) == Some("Panel Menu")).collect();
    (fixture, buttons)
}

/// A panel with no rows of its own shows no menu button, unless the dock shows the button on every group; that
/// button's menu holds the dock's own rows.
#[trial]
fn a_dock_that_shows_the_panel_menu_always_gives_every_group_the_button() {
    let (_, hidden) = menu_buttons(DockConfig::default());
    assert!(hidden.is_empty(), "no button for panels without rows");
    let (mut fixture, shown) = menu_buttons(DockConfig::default().panel_menu_always(true));
    assert_eq!(shown.len(), 2, "each group shows its panel menu button");
    fixture.click(&shown[0]).idle(2);
    assert!(fixture.by_label("Float").is_some(), "the menu holds the dock's own rows");
}

/// A host with no rows of its own that hides every dock row.
struct NoRows;

impl DockPanels<usize> for NoRows {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn show_dock_menu_command(&self, _: &usize, _: craft_ui::docking::DockCommands) -> bool {
        false
    }
}

/// A group whose menu would have no rows shows no panel menu button, though the dock shows the button on every group,
/// and a right click on its tab opens no menu.
#[trial]
fn a_group_whose_panel_menu_would_be_empty_has_no_menu() {
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![0usize, 1], 0)), Vec::new())));
    let specs = Tracked::new(Specs);
    let config = DockConfig::default().panel_menu_always(true);
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut NoRows, config.clone()).show(ui);
    });
    fixture.room(Vec2::new(800.0, 600.0)).settle();
    assert!(fixture.by_label("Panel Menu").is_none(), "no button for a menu without rows");
    let tab = fixture.by_label("Panel 0").expect("the shown panel's tab");
    right_click(&mut fixture, &tab);
    assert!(fixture.by_role(Role::MENU).is_empty(), "the context request opened no menu");
}

/// With the first group's tabs focused, Float in the second group's panel menu floats the second group's panel.
#[trial]
fn a_panel_menu_command_reaches_the_group_whose_button_opened_it() {
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![0, 1], 0), Node::tabs(vec![2, 3], 0));
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
    let (held, specs) = (Rc::clone(&workspace), Tracked::new(Specs));
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = held.borrow().clone();
        DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut Panels, DockConfig::default()).show(ui);
        *held.borrow_mut() = shown;
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    // Tab from nothing focuses the first group's tabs; a click on a tab leaves focus where it is.
    fixture.key(Key::Tab, Modifiers::NONE).idle(1);
    assert!(fixture.focused_stop().is_some(), "Tab focused the first group's tabs");
    let buttons: Vec<_> =
        fixture.by_role(Role::BUTTON).into_iter().filter(|button| fixture.tree().name_of(button.node) == Some("Panel Menu")).collect();
    assert_eq!(buttons.len(), 2, "each group shows its panel menu button");
    fixture.click(&buttons[1]).idle(2);
    let float = fixture.by_label("Float").expect("the menu's Float row");
    fixture.click(&float).idle(2);
    let shown = workspace.borrow();
    let layout = shown.layout();
    let floated: Vec<usize> = layout.floating.iter().flat_map(|window| window.panels().copied().collect::<Vec<_>>()).collect();
    assert_eq!(floated, vec![2], "Float reaches the group whose menu ran it");
}

/// A host whose panels have one row of their own, a submenu named Host Rows.
struct Hosted;

impl DockPanels<usize> for Hosted {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn panel_rows(&mut self, _: &usize) -> Vec<PanelRow> {
        vec![PanelRow::Submenu("Host Rows".into(), Vec::new())]
    }
}

/// `DockMenuOrder::DockFirst` lists the dock's rows before the host's, Close before Float; the default
/// lists the host's rows first.
#[trial]
fn a_dock_first_panel_menu_lists_closing_then_floating_then_the_host_rows() {
    use craft_ui::docking::DockMenuOrder;
    let tops = |config: DockConfig| {
        let root = Node::tabs(vec![0usize, 1], 0);
        let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
        let specs = Tracked::new(Specs);
        let mut fixture = Fixture::new(move |ui| {
            DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut Hosted, config.clone()).show(ui);
        });
        fixture.room(Vec2::new(800.0, 600.0)).settle();
        let button = fixture.by_label("Panel Menu").expect("the panel menu button");
        fixture.click(&button).idle(2);
        let top = |label: &str| fixture.by_label(label).map(|row| row.rect.top()).unwrap_or_else(|| panic!("the menu lists {label}"));
        (top("Host Rows"), top("Close"), top("Float"))
    };
    let (host, close, undock) = tops(DockConfig::default());
    assert!(host < undock && host < close, "by default the host's rows come first: {host} {close} {undock}");
    let (host, close, undock) = tops(DockConfig::default().menu_order(DockMenuOrder::DockFirst));
    assert!(close < undock, "Close comes before Float: {close} {undock}");
    assert!(undock < host, "the dock's rows come before the host's: {undock} {host}");
}

/// A host whose panels close their own document in place of the dock's Close Panel row: a row keyed `close`.
struct ClosesItsDocument;

impl DockPanels<usize> for ClosesItsDocument {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn panel_rows(&mut self, _: &usize) -> Vec<PanelRow> {
        vec![PanelRow::Submenu("Host Rows".into(), Vec::new()), PanelRow::keyed("close", PanelRow::Submenu("Close Document".into(), Vec::new()))]
    }

    fn show_dock_menu_command(&self, _: &usize, command: craft_ui::docking::DockCommands) -> bool {
        command != craft_ui::docking::DockCommands::ClosePanel
    }
}

/// Under `DockMenuOrder::DockFirst` a host's own closing row stands where the dock's Close Panel would, before the
/// dock's floating rows, though the host lists it after its other rows.
#[trial]
fn a_dock_first_panel_menu_lists_the_hosts_closing_row_first() {
    use craft_ui::docking::DockMenuOrder;
    let root = Node::tabs(vec![0usize, 1], 0);
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let specs = Tracked::new(Specs);
    let config = DockConfig::default().menu_order(DockMenuOrder::DockFirst);
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut ClosesItsDocument, config.clone()).show(ui);
    });
    fixture.room(Vec2::new(800.0, 600.0)).settle();
    let button = fixture.by_label("Panel Menu").expect("the panel menu button");
    fixture.click(&button).idle(2);
    assert!(fixture.by_label("Close").is_none(), "the host hid the dock's Close");
    let top = |label: &str| fixture.by_label(label).map(|row| row.rect.top()).unwrap_or_else(|| panic!("the menu lists {label}"));
    let (close, undock, host) = (top("Close Document"), top("Float"), top("Host Rows"));
    assert!(close < undock && undock < host, "the host's closing row, the dock's rows, then the host's others: {close} {undock} {host}");
}

struct PanelMenuWithCloseOnly;

impl DockPanels<usize> for PanelMenuWithCloseOnly {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn panel_rows(&mut self, _: &usize) -> Vec<PanelRow> {
        vec![PanelRow::Submenu("Panel commands".into(), Vec::new())]
    }

    fn dock_menu_close_only(&self, panel: &usize) -> bool {
        *panel == 0
    }
}

#[trial]
fn a_single_panel_can_keep_only_the_dock_closing_rows() {
    use craft_ui::docking::DockMenuOrder;
    let menu_rows = |active, config: DockConfig| {
        let root = Node::tabs(vec![0usize, 1], active);
        let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
        let specs = Tracked::new(Specs);
        let mut fixture = Fixture::new(move |ui| {
            DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut PanelMenuWithCloseOnly, config.clone()).show(ui);
        });
        fixture.room(Vec2::new(800.0, 600.0)).settle();
        let opener = fixture.by_label("Panel Menu").expect("the panel menu button");
        fixture.click(&opener).idle(2);
        let mut rows: Vec<_> =
            [Role::MENU_ITEM, Role::MENU_ITEM_CHECK_BOX, Role::MENU_ITEM_RADIO].into_iter().flat_map(|role| fixture.by_role(role)).collect();
        rows.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
        let menu_top = fixture.by_role(Role::MENU).first().expect("the open panel menu").rect.top();
        let first_row_offset = rows.first().expect("the first menu row").rect.top() - menu_top;
        (rows.into_iter().filter_map(|row| fixture.tree().name_of(row.node).map(str::to_owned)).collect::<Vec<_>>(), first_row_offset)
    };
    let config = DockConfig::default().close_others_item(true).maximize_item(true).group_order_items(true);
    assert_eq!(menu_rows(0, config.clone()).0, ["Panel commands", "Close", "Close Tab Group"]);
    let (other, _) = menu_rows(1, config.clone());
    assert!(other.iter().any(|row| row == "Float"), "the other panel keeps its dock rows");

    let config = config.close_menu_items(false);
    let (host_first, host_first_offset) = menu_rows(0, config.clone());
    let (dock_first, dock_first_offset) = menu_rows(0, config.menu_order(DockMenuOrder::DockFirst));
    assert_eq!(host_first, ["Panel commands"]);
    assert_eq!(dock_first, host_first);
    assert_eq!(dock_first_offset, host_first_offset, "an empty dock section adds no divider above the host row");
}

/// A host whose panel 0 keeps only the dock's closing rows after its own row, a submenu named Host Rows; its other
/// panels keep every dock row.
struct ClosingRowsOnly;

impl DockPanels<usize> for ClosingRowsOnly {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn panel_rows(&mut self, _: &usize) -> Vec<PanelRow> {
        vec![PanelRow::Submenu("Host Rows".into(), Vec::new())]
    }

    fn show_dock_menu_command(&self, panel: &usize, command: craft_ui::docking::DockCommands) -> bool {
        use craft_ui::docking::DockCommands;
        *panel != 0 || matches!(command, DockCommands::ClosePanel | DockCommands::CloseGroup)
    }
}

/// A panel whose host keeps only Close and Close Tab Group lists its own rows and then those two, with none of the
/// dock's floating, moving or framing rows, though the config shows them; a panel of another group keeps its Float,
/// Float Tab Group, Move Panel To, Close and Close Tab Group rows. These groups are in no dock column, so they have no
/// group-order rows.
#[trial]
fn a_panel_menu_the_host_keeps_to_its_closing_rows_ends_with_close_and_close_tab_group() {
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![0usize, 1], 0), Node::tabs(vec![2, 3], 0));
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let specs = Tracked::new(Specs);
    let config = DockConfig::default().maximize_item(true).close_others_item(true).group_order_items(true);
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut ClosingRowsOnly, config.clone()).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    let buttons = |fixture: &Fixture| -> Vec<Target> {
        fixture.by_role(Role::BUTTON).into_iter().filter(|button| fixture.tree().name_of(button.node) == Some("Panel Menu")).collect()
    };
    let dock_rows = ["Float", "Float Tab Group", "Move Panel To", "Maximize Frame", "Close Other Panels in Group"];
    let shown = buttons(&fixture);
    assert_eq!(shown.len(), 2, "each group shows its panel menu button");
    fixture.click(&shown[0]).idle(2);
    let top = |fixture: &Fixture, label: &str| fixture.by_label(label).map(|row| row.rect.top()).unwrap_or_else(|| panic!("the menu lists {label}"));
    let (host, close, group) = (top(&fixture, "Host Rows"), top(&fixture, "Close"), top(&fixture, "Close Tab Group"));
    assert!(host < close && close < group, "the host's rows, then Close, then Close Tab Group: {host} {close} {group}");
    for row in dock_rows {
        assert!(fixture.by_label(row).is_none(), "panel 0's menu leaves out {row}");
    }
    fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    assert!(fixture.by_label("Close Tab Group").is_none(), "Escape closed panel 0's menu");
    let shown = buttons(&fixture);
    fixture.click(&shown[1]).idle(2);
    for row in ["Float", "Float Tab Group", "Move Panel To", "Close", "Close Tab Group"] {
        assert!(fixture.by_label(row).is_some(), "panel 2's menu keeps {row}");
    }
}

/// In a dock's column, where a group's menu also offers Minimize and Move Group Up and Down, a panel whose host keeps
/// only Close and Close Tab Group leaves out those three as well; the column's other group keeps them.
#[trial]
fn a_docked_panel_menu_the_host_keeps_to_its_closing_rows_leaves_out_the_group_order_rows() {
    let column = Column::new(vec![Group::new(vec![0usize, 1], 0), Group::new(vec![2, 3], 0)]);
    let root = Node::split(Axis::X, SplitSize::Ratio(0.4), Node::dock(DockEdge::Start, vec![column]), Node::tabs(vec![4], 0));
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let specs = Tracked::new(Specs);
    let config = DockConfig::default().group_order_items(true);
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut ClosingRowsOnly, config.clone()).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    // The column's panel menu buttons, upper group first: those left of the tab of panel 4, which sits beside the dock.
    let column_buttons = |fixture: &Fixture| -> Vec<Target> {
        let beside = fixture.by_label("Panel 4").expect("the tab of the group beside the dock").rect.left();
        let mut buttons: Vec<Target> = fixture
            .by_role(Role::BUTTON)
            .into_iter()
            .filter(|button| fixture.tree().name_of(button.node) == Some("Panel Menu") && button.rect.center().x < beside)
            .collect();
        buttons.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
        buttons
    };
    let order_rows = ["Minimize", "Move Group Up", "Move Group Down"];
    let shown = column_buttons(&fixture);
    assert_eq!(shown.len(), 2, "each group of the column shows its panel menu button");
    fixture.click(&shown[0]).idle(2);
    assert!(fixture.by_label("Close Tab Group").is_some(), "panel 0's menu keeps Close Tab Group");
    for row in order_rows {
        assert!(fixture.by_label(row).is_none(), "panel 0's menu leaves out {row}");
    }
    fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    assert!(fixture.by_label("Close Tab Group").is_none(), "Escape closed panel 0's menu");
    let shown = column_buttons(&fixture);
    fixture.click(&shown[1]).idle(2);
    for row in order_rows {
        assert!(fixture.by_label(row).is_some(), "panel 2's menu keeps {row}");
    }
}

/// The group's header parts at its end edge come after its tabs in Tab order, in the order they sit: the drag band,
/// then the panel menu button.
#[trial]
fn tab_reaches_the_tabs_then_the_drag_band_then_the_panel_menu_button() {
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![0, 1], 0)), Vec::new())));
    let specs = Tracked::new(Specs);
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut Panels, DockConfig::default()).show(ui);
    });
    fixture.room(Vec2::new(800.0, 600.0)).settle();
    // Tab from nothing reaches the tabs first.
    fixture.key(Key::Tab, Modifiers::NONE).idle(1);
    assert!(fixture.focused_stop().is_some(), "Tab focused the tabs");
    let mut parts = Vec::new();
    for _ in 0..2 {
        fixture.key(Key::Tab, Modifiers::NONE).idle(1);
        parts.push(fixture.focused_stop().and_then(|(_, part)| part).map(|part| part.key));
    }
    assert_eq!(parts, vec![Some(PartKey::new("grip")), Some(PartKey::new("panel_menu"))], "Tab order after the tabs");
}

/// A panel in a column collapsed to icons shows in its flyout: its Window menu row opens the flyout, is checked while
/// the flyout is open, and closes it on a second pick; the row of a panel elsewhere asks for an action instead.
#[trial]
fn the_window_menu_opens_and_closes_the_flyout_of_a_panel_in_a_collapsed_column() {
    let mut iconic = Column::new(vec![Group::new(vec![2], 0)]);
    iconic.iconic = true;
    let dock = Node::dock(DockEdge::Start, vec![iconic]);
    let layout = Layout::new(Some(Node::split(Axis::X, SplitSize::FixedFirst(40.0), dock, Node::tabs(vec![1], 0))), Vec::new());
    let flyout: Rc<RefCell<Option<usize>>> = Rc::default();
    let actions: Rc<RefCell<Vec<Action<usize>>>> = Rc::default();
    let (open, taken) = (Rc::clone(&flyout), Rc::clone(&actions));
    let mut fixture = Fixture::new(move |ui| {
        let shown = *open.borrow();
        let mut menu_open = true;
        Menu::new("Window").open(Bind::bound(&mut menu_open)).show(ui, |ui, _| {
            let out = WindowMenuRows::new(&layout, &Tracked::new(Specs), &[1, 2]).flyout(shown.as_ref()).show(ui);
            if let Some(next) = out.flyout {
                *open.borrow_mut() = next;
            }
            taken.borrow_mut().extend(out.action);
        });
    });
    fixture.settle();
    for expected in [Some(2), None] {
        let row = fixture.by_label("Panel 2").expect("the collapsed panel's row shows");
        fixture.click(&row).settle();
        assert_eq!(*flyout.borrow(), expected, "the row opens, then closes, the panel's flyout");
    }
    assert!(actions.borrow().is_empty(), "the collapsed panel's row changes no layout: {:?}", actions.borrow());
    let row = fixture.by_label("Panel 1").expect("the docked panel's row shows");
    fixture.click(&row).settle();
    assert_eq!(*actions.borrow(), vec![Action::close(1)], "the row of a showing panel closes it");
    assert_eq!(*flyout.borrow(), None, "and leaves the flyout alone");
}

/// A dock whose start column is collapsed to icons, holding the group [2, 3] over the group [4], beside the canvas
/// panel 1; and the workspace it edits.
fn collapsed_dock(config: DockConfig) -> (Fixture, Rc<RefCell<Arc<Workspace<usize>>>>) {
    collapsed_dock_of(config, Specs, Bare)
}

/// [`collapsed_dock`] with the panel specs `specs` and the host `host`.
fn collapsed_dock_of<S: PanelSpecs<usize> + PlainData + 'static, H: DockPanels<usize> + 'static>(
    config: DockConfig,
    specs: S,
    host: H,
) -> (Fixture, Rc<RefCell<Arc<Workspace<usize>>>>) {
    collapsed_dock_keeping(config, specs, host, None)
}

/// [`collapsed_dock_of`] with the host hiding every panel except those in `keep`, when given.
fn collapsed_dock_keeping<S: PanelSpecs<usize> + PlainData + 'static, H: DockPanels<usize> + 'static>(
    config: DockConfig,
    specs: S,
    mut host: H,
    keep: Option<BTreeSet<PanelKey>>,
) -> (Fixture, Rc<RefCell<Arc<Workspace<usize>>>>) {
    let keep = keep.map(Tracked::new);
    let mut iconic = Column::new(vec![Group::new(vec![2, 3], 0), Group::new(vec![4], 0)]);
    iconic.iconic = true;
    let dock = Node::dock(DockEdge::Start, vec![iconic]);
    let root = Node::split(Axis::X, SplitSize::FixedFirst(40.0), dock, Node::tabs(vec![1], 0));
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
    let (held, specs) = (Rc::clone(&workspace), Tracked::new(specs));
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = held.borrow().clone();
        let mut area = DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut host, config.clone());
        if let Some(keep) = keep.as_ref() {
            area = area.hide(HidePanels::Except(keep));
        }
        area.show(ui);
        *held.borrow_mut() = shown;
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    (fixture, workspace)
}

/// Panels named by number, panel 2 not closable.
#[derive(PlainData)]
struct SecondStays;

impl PanelSpecs<usize> for SecondStays {
    fn spec(&self, panel: &usize) -> PanelSpec {
        PanelSpec::new(format!("Panel {panel}"))
    }

    fn permissions(&self, panel: &usize) -> craft_behavior::dock::Permissions {
        craft_behavior::dock::Permissions::ALL.closable(*panel != 2)
    }
}

/// Whether the row labeled `label` is shown and disabled.
fn disabled(fixture: &Fixture, label: &str) -> bool {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
    fixture.tree().is_disabled_key(target.node)
}

/// The panels the layout of `workspace` holds, in order.
fn panels_of(workspace: &Rc<RefCell<Arc<Workspace<usize>>>>) -> Vec<usize> {
    workspace.borrow().layout().panels().into_iter().copied().collect()
}

/// Whether the start column of `workspace` is collapsed to icons.
fn collapsed(workspace: &Rc<RefCell<Arc<Workspace<usize>>>>) -> bool {
    let shown = workspace.borrow();
    match shown.layout().root.as_ref() {
        Some(Node::Split { first, .. }) => matches!(&**first, Node::Dock { columns, .. } if columns.first().is_some_and(|column| column.iconic)),
        _ => false,
    }
}

/// A secondary press and release on `target`, then idle frames.
fn right_click(fixture: &mut Fixture, target: &Target) {
    let at = target.rect.center();
    let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    fixture.frame(vec![pointer::moved(at)]).frame(vec![button(true)]).frame(vec![button(false)]).idle(2);
}

/// A right click on the icon of a panel in a collapsed column opens that panel's menu, and its Close closes the panel
/// whose icon was clicked, not the first panel of its group or column.
#[trial]
fn a_right_click_on_a_collapsed_icon_opens_its_menu_and_close_closes_that_panel() {
    let (mut fixture, workspace) = collapsed_dock(DockConfig::default());
    assert!(fixture.by_label("Close").is_none(), "no menu before the right click");
    let icon = fixture.by_label("Panel 3").expect("the second icon of the first group");
    right_click(&mut fixture, &icon);
    for row in ["Close", "Close Tab Group", "Expand Panels", "Auto-Collapse Iconic Panels"] {
        assert!(fixture.by_label(row).is_some(), "the icon menu holds {row}");
    }
    let close = fixture.by_label("Close").expect("the menu's Close row");
    fixture.click(&close).idle(2);
    assert_eq!(panels_of(&workspace), vec![2, 4, 1], "Close closed panel 3 only");
    assert!(fixture.by_label("Close Tab Group").is_none(), "the menu closed after the pick");
}

/// Shift+F10 on a focused icon opens the same menu, and its Expand Panels expands the column.
#[trial]
fn shift_f10_on_a_focused_icon_opens_its_menu_and_expand_panels_expands_the_column() {
    let (mut fixture, workspace) = collapsed_dock(DockConfig::default());
    let mut on_icon = false;
    for _ in 0..8 {
        fixture.key(Key::Tab, Modifiers::NONE).idle(1);
        if fixture.focused_stop().and_then(|(_, part)| part).is_some_and(|part| part.key == PartKey::new("cell")) {
            on_icon = true;
            break;
        }
    }
    assert!(on_icon, "Tab reaches an icon of the collapsed column");
    fixture.key(Key::F10, Modifiers::SHIFT).idle(2);
    let expand = fixture.by_label("Expand Panels").expect("Shift+F10 opened the icon menu");
    fixture.click(&expand).idle(2);
    assert!(!collapsed(&workspace), "Expand Panels expanded the column");
}

/// A dock that hides the close rows leaves them out of the icon menu too, which keeps the column's own rows.
#[trial]
fn the_icon_menu_follows_the_docks_close_rows_setting() {
    let (mut fixture, workspace) = collapsed_dock(DockConfig::default().close_menu_items(false));
    let icon = fixture.by_label("Panel 4").expect("the icon of the second group");
    right_click(&mut fixture, &icon);
    assert!(fixture.by_label("Expand Panels").is_some(), "the menu opened with the column's rows");
    assert!(fixture.by_label("Close Tab Group").is_none(), "no close rows when the dock hides them");
    assert_eq!(panels_of(&workspace), vec![2, 3, 4, 1], "opening the menu changed no layout");
}

/// A host that hides the dock's Close row hides it in the icon menu too, which keeps Close Tab Group.
#[trial]
fn the_icon_menu_leaves_out_close_when_the_host_hides_it() {
    let (mut fixture, _) = collapsed_dock_of(DockConfig::default(), Specs, ClosesItsDocument);
    let icon = fixture.by_label("Panel 3").expect("the second icon of the first group");
    right_click(&mut fixture, &icon);
    assert!(fixture.by_label("Close").is_none(), "the host hid the dock's Close");
    assert!(fixture.by_label("Close Tab Group").is_some(), "Close Tab Group stays");
}

/// Close Tab Group in an icon's menu is disabled when a panel of the icon's group may not close, while Close follows
/// the icon's own panel.
#[trial]
fn close_tab_group_in_the_icon_menu_needs_every_panel_of_the_group_to_close() {
    let (mut fixture, _) = collapsed_dock_of(DockConfig::default(), SecondStays, Bare);
    let icon = fixture.by_label("Panel 3").expect("the second icon of the first group");
    right_click(&mut fixture, &icon);
    assert!(!disabled(&fixture, "Close"), "panel 3 may close");
    assert!(disabled(&fixture, "Close Tab Group"), "panel 2 of the group may not close");
}

/// Close Tab Group in an icon's menu counts the panels of the group the host hides: with panel 2, which may not close,
/// hidden, the row stays disabled, as closing the group would fail on panel 2.
#[trial]
fn close_tab_group_in_the_icon_menu_counts_the_hidden_panels_of_the_group() {
    let keep = BTreeSet::from([PanelKey::of(&1usize), PanelKey::of(&3usize), PanelKey::of(&4usize)]);
    let (mut fixture, workspace) = collapsed_dock_keeping(DockConfig::default(), SecondStays, Bare, Some(keep));
    assert!(fixture.by_label("Panel 2").is_none(), "the host hides panel 2");
    let icon = fixture.by_label("Panel 3").expect("the icon of the first group's shown panel");
    right_click(&mut fixture, &icon);
    assert!(!disabled(&fixture, "Close"), "panel 3 may close");
    assert!(disabled(&fixture, "Close Tab Group"), "hidden panel 2 of the group may not close");
    assert_eq!(panels_of(&workspace), vec![2, 3, 4, 1], "opening the menu changed no layout");
}

/// Floats panel 2 through the panel menu of the second group.
fn float_second_group(fixture: &mut Fixture) {
    let buttons: Vec<_> =
        fixture.by_role(Role::BUTTON).into_iter().filter(|button| fixture.tree().name_of(button.node) == Some("Panel Menu")).collect();
    fixture.click(&buttons[1]).idle(2);
    let float = fixture.by_label("Float").expect("the menu's Float row");
    fixture.click(&float).idle(2);
}

/// An undo that brings back the workspace from before a float keeps the area's next window off the id the undone
/// window had: the area remembers the ids it has shown.
#[trial]
fn a_window_floated_after_an_undo_takes_a_new_id() {
    for given in [true, false] {
        let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![0, 1], 0), Node::tabs(vec![2, 3], 0));
        let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
        let (held, specs) = (Rc::clone(&workspace), Tracked::new(Specs));
        let mut fixture = Fixture::new(move |ui| {
            let mut live = held.borrow_mut();
            if given {
                let output = DockArea::new("Dock", Bind::given(Arc::clone(&live)), &specs, &mut Panels, DockConfig::default()).show(ui);
                if let Some(candidate) = output.edit.landed() {
                    Workspace::install(&mut live, Arc::clone(candidate));
                }
            } else {
                DockArea::new("Dock", Bind::bound(&mut *live), &specs, &mut Panels, DockConfig::default()).show(ui);
            }
        });
        fixture.room(Vec2::new(1200.0, 600.0)).settle();
        let older = Arc::clone(&workspace.borrow());
        float_second_group(&mut fixture);
        let undone: Vec<u64> = workspace.borrow().layout().floating.iter().map(|window| window.id).collect();
        assert_eq!(undone.len(), 1, "Float made a window");
        *workspace.borrow_mut() = older;
        fixture.settle();
        float_second_group(&mut fixture);
        let ids: Vec<u64> = workspace.borrow().layout().floating.iter().map(|window| window.id).collect();
        assert_eq!(ids.len(), 1, "Float made a window again");
        assert_ne!(ids, undone, "the window after the undo does not take the undone window's id");
    }
}

/// With the group order rows on, a floating window's panel menu offers Minimize as a docked group's does, and the row
/// minimizes the window's group.
#[trial]
fn a_floating_windows_panel_menu_minimizes_it() {
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![0, 1], 0), Node::tabs(vec![2, 3], 0));
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
    let (held, specs) = (Rc::clone(&workspace), Tracked::new(Specs));
    let config = DockConfig::default().group_order_items(true);
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut *held.borrow_mut()), &specs, &mut Panels, config.clone()).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    float_second_group(&mut fixture);
    let minimized = |workspace: &Rc<RefCell<Arc<Workspace<usize>>>>| {
        let layout = workspace.borrow().layout().clone();
        layout.place(&2).and_then(|place| layout.group(&place).map(|group| group.minimized))
    };
    assert_eq!(minimized(&workspace), Some(false), "panel 2 floats in an expanded window");
    let window_menu = fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .rfind(|button| fixture.tree().name_of(button.node) == Some("Panel Menu"))
        .expect("the window's panel menu button");
    fixture.click(&window_menu).idle(2);
    let minimize = fixture.by_label("Minimize").expect("the window's menu offers Minimize");
    fixture.click(&minimize).idle(2);
    assert_eq!(minimized(&workspace), Some(true), "Minimize minimizes the floating window");
}

/// A host that names each group's panel-menu button after its panel.
struct KeyedMenu;

impl DockPanels<usize> for KeyedMenu {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn menu_key(&self, panel: &usize) -> Option<Arc<str>> {
        Some(format!("menu.{panel}").into())
    }

    /// A host row, so the group shows its panel menu button.
    fn panel_rows(&mut self, _: &usize) -> Vec<PanelRow> {
        vec![PanelRow::Separator]
    }
}

/// The dock's own rows of a group menu are keyed under the key the host gave the group's panel-menu button, so a
/// script finds a row from the button's key.
#[trial]
fn the_dock_rows_of_a_group_menu_are_keyed_under_its_menu_buttons_key() {
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![0, 1], 0)), Vec::new())));
    let specs = Tracked::new(Specs);
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut KeyedMenu, DockConfig::default()).show(ui);
    });
    fixture.room(Vec2::new(800.0, 600.0)).settle();
    let button = fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .find(|button| fixture.tree().name_of(button.node) == Some("Panel Menu"))
        .expect("the panel menu button");
    let button_key = fixture.tree().key_of(button.node).map(str::to_owned).expect("the button takes the host's key");
    fixture.click(&button).idle(2);
    let float = fixture.by_label("Float").expect("the menu's Float row");
    let row_key = fixture.tree().key_of(float.node).map(str::to_owned).expect("the Float row is keyed");
    assert!(row_key.starts_with(&format!("{button_key}.")), "the row key {row_key} is under the button key {button_key}");
}

/// The labels of the dock's Float, Float Tab Group, Close and Close Tab Group rows the open panel menu lists under the
/// root value `names`.
fn dock_row_labels(names: craft_ui::docking::DockCommandNames) -> Vec<&'static str> {
    let root = Node::tabs(vec![0usize, 1], 0);
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let specs = Tracked::new(Specs);
    let mut fixture = Fixture::new(move |ui| {
        craft_ui::runtime::env::with_env(
            ui,
            |overrides| {
                overrides.values.set(names);
            },
            |ui| {
                DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut Hosted, DockConfig::default()).show(ui);
            },
        );
    });
    fixture.room(Vec2::new(800.0, 600.0)).settle();
    let button = fixture.by_label("Panel Menu").expect("the panel menu button");
    fixture.click(&button).idle(2);
    ["Float", "Float Tab Group", "Close", "Close Tab Group", "Undock Panel", "Undock Panel Group", "Close Panel", "Close Panel Group"]
        .into_iter()
        .filter(|label| fixture.by_label(label).is_some())
        .collect()
}

/// By default the dock's panel commands keep their own short labels; under `DockCommandNames::Panel` (FilmCraft's)
/// they name what they act on.
#[trial]
fn the_dock_commands_read_their_short_labels_unless_the_app_names_them_by_panel() {
    use craft_ui::docking::DockCommandNames;
    assert_eq!(dock_row_labels(DockCommandNames::Short), ["Float", "Float Tab Group", "Close", "Close Tab Group"]);
    assert_eq!(dock_row_labels(DockCommandNames::Panel), ["Undock Panel", "Undock Panel Group", "Close Panel", "Close Panel Group"]);
}

/// The widest thing painted inside the first panel menu button, short of the button's own face: its glyph.
fn menu_glyph_width(config: DockConfig) -> f32 {
    let (mut fixture, buttons) = menu_buttons(config.panel_menu_always(true).panel_menu_icon(craft_behavior::IconId::new("menu")));
    let button = buttons.first().expect("a panel menu button").rect;
    let mut stack: Vec<egui::Shape> = fixture.frame_shapes();
    let mut widest: f32 = 0.0;
    while let Some(shape) = stack.pop() {
        if let egui::Shape::Vec(nested) = shape {
            stack.extend(nested);
            continue;
        }
        let bounds = shape.visual_bounding_rect();
        if bounds.is_positive() && button.expand(0.5).contains_rect(bounds) && bounds.width() < button.width() - 1.0 {
            widest = widest.max(bounds.width());
        }
    }
    widest
}

/// A dock that asks for tool glyphs draws its panel menu mark at the icon size, larger than the control glyph it has by
/// default, in a button of the same size.
#[trial]
fn a_dock_can_draw_its_panel_menu_glyph_at_the_icon_size() {
    let control = menu_glyph_width(DockConfig::default());
    let tool = menu_glyph_width(DockConfig::default().panel_menu_glyphs(craft_ui::style::GlyphRole::Tool));
    assert!(control > 0.0 && tool > control + 2.0, "the tool glyph is the larger mark: {tool} against {control}");
    let size = |config: DockConfig| menu_buttons(config.panel_menu_always(true)).1.first().map(|button| button.rect.size());
    assert_eq!(
        size(DockConfig::default()),
        size(DockConfig::default().panel_menu_glyphs(craft_ui::style::GlyphRole::Tool)),
        "the button keeps its size"
    );
}

/// The menu row named `name`, plain or checkable (the tabs of a group carry the same names).
fn menu_row(fixture: &Fixture, name: &str) -> Option<Target> {
    [Role::MENU_ITEM, Role::MENU_ITEM_CHECK_BOX, Role::MENU_ITEM_RADIO]
        .into_iter()
        .flat_map(|role| fixture.by_role(role))
        .find(|row| fixture.tree().name_of(row.node) == Some(name))
}

/// With the Tab Group item on, the panel menu starts with the Tab Group submenu: it lists the group's tabs in tab
/// order with only the active one checked, and picking a tab makes it the group's active panel (photocraft#19814).
#[trial]
fn the_tab_group_submenu_lists_the_groups_tabs_and_picking_one_shows_it() {
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![0, 1, 2], 1)), Vec::new())))));
    let (held, specs) = (Rc::clone(&workspace), Tracked::new(Specs));
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = held.borrow().clone();
        DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut Panels, DockConfig::default().tab_group_item(true)).show(ui);
        *held.borrow_mut() = shown;
    });
    fixture.room(Vec2::new(800.0, 600.0)).settle();
    let button = fixture.by_role(Role::BUTTON).into_iter().find(|button| fixture.tree().name_of(button.node) == Some("Panel Menu"));
    fixture.click(&button.expect("the group's panel menu button")).idle(2);
    let tab_group = menu_row(&fixture, "Tab Group").expect("the menu's Tab Group row");
    let float = menu_row(&fixture, "Float").expect("the menu's Float row");
    assert!(tab_group.rect.center().y < float.rect.center().y, "Tab Group comes before the dock's rows");
    fixture.frame(vec![craft_ui::testing::pointer::moved(tab_group.rect.center())]).idle(2);
    let rows: Vec<Target> = (0..3).map(|panel| menu_row(&fixture, &format!("Panel {panel}")).expect("a tab's submenu row")).collect();
    assert!(rows.windows(2).all(|pair| pair[0].rect.center().y < pair[1].rect.center().y), "the rows follow the tab order");
    let checked: Vec<bool> = rows.iter().map(|row| fixture.tree().toggled_of(row.node) == Some(Mixed::Same(true))).collect();
    assert_eq!(checked, vec![false, true, false], "only the active tab is checked");
    fixture.click(&rows[2]).idle(2);
    let shown = workspace.borrow();
    assert!(matches!(shown.layout().root, Some(Node::Tabs { active: 2, .. })), "the picked tab is the active one");
}

/// A host whose panel menu holds a plain row, a row the user hid and a row the user coloured.
struct Customized;

impl DockPanels<usize> for Customized {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn panel_rows(&mut self, _: &usize) -> Vec<PanelRow> {
        vec![
            PanelRow::Command("Plain Row".into()),
            PanelRow::Separator,
            PanelRow::hidden(PanelRow::Command("Secret Row".into())),
            PanelRow::Separator,
            PanelRow::tinted(craft_theme::Rgba::rgb(190, 60, 60), PanelRow::Command("Coloured Row".into())),
        ]
    }
}

/// The fills painted as rects that span most of `row`'s height inside it: a row's highlight or tint.
fn row_fills(fixture: &mut Fixture, row: egui::Rect) -> Vec<egui::Color32> {
    let mut stack: Vec<egui::Shape> = fixture.frame_shapes();
    let mut fills = Vec::new();
    while let Some(shape) = stack.pop() {
        match shape {
            egui::Shape::Vec(nested) => stack.extend(nested),
            egui::Shape::Rect(rect) if rect.fill.a() > 0 && row.expand(0.5).contains_rect(rect.rect) && rect.rect.height() > row.height() / 2.0 => {
                fills.push(rect.fill);
            }
            _ => {}
        }
    }
    fills
}

/// A row the host hid is left out of its panel menu, which then ends with Show All Menu Items after the dock's rows; a
/// row it coloured is filled. Show All Menu Items keeps the menu open and shows the hidden row in its place, without
/// itself, and the menu's next opening hides the row again (photocraft#14447).
#[trial]
fn a_hidden_row_leaves_the_panel_menu_until_show_all_menu_items_runs() {
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![0usize, 1], 0)), Vec::new())));
    let specs = Tracked::new(Specs);
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut Customized, DockConfig::default()).show(ui);
    });
    fixture.room(Vec2::new(800.0, 600.0)).settle();
    let button = fixture.by_label("Panel Menu").expect("the panel menu button");
    fixture.click(&button).idle(2);
    assert!(menu_row(&fixture, "Secret Row").is_none(), "the hidden row is left out");
    let show_all = menu_row(&fixture, "Show All Menu Items").expect("a menu with a hidden row ends with Show All Menu Items");
    let last = [Role::MENU_ITEM, Role::MENU_ITEM_CHECK_BOX, Role::MENU_ITEM_RADIO]
        .into_iter()
        .flat_map(|role| fixture.by_role(role))
        .map(|row| row.rect.center().y)
        .fold(f32::MIN, f32::max);
    assert!(show_all.rect.center().y >= last, "Show All Menu Items is the menu's last row, after the dock's");
    let float = menu_row(&fixture, "Float").expect("the dock's Float row");
    assert!(float.rect.center().y < show_all.rect.center().y, "the dock's rows come before Show All Menu Items");
    let plain = menu_row(&fixture, "Plain Row").expect("the plain row").rect;
    let coloured = menu_row(&fixture, "Coloured Row").expect("the coloured row").rect;
    assert!(row_fills(&mut fixture, plain).is_empty(), "the plain row has no fill");
    assert!(!row_fills(&mut fixture, coloured).is_empty(), "the coloured row is filled with its colour");

    fixture.click(&show_all).idle(2);
    let secret = menu_row(&fixture, "Secret Row").expect("Show All Menu Items shows the hidden row in the open menu");
    assert!(plain.center().y < secret.rect.center().y, "the hidden row shows in its place");
    assert!(menu_row(&fixture, "Show All Menu Items").is_none(), "with every row shown, Show All Menu Items goes");

    fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    assert!(menu_row(&fixture, "Plain Row").is_none(), "Escape closed the menu");
    let button = fixture.by_label("Panel Menu").expect("the panel menu button");
    fixture.click(&button).idle(2);
    assert!(menu_row(&fixture, "Secret Row").is_none(), "the next opening hides the row again");
    assert!(menu_row(&fixture, "Show All Menu Items").is_some(), "and ends with Show All Menu Items again");
}

/// Panel zero keeps only the dock's closing commands and can supply a button-only row.
struct EmptyClosingMenu {
    button_rows: bool,
    tab_rows: bool,
}

impl DockPanels<usize> for EmptyClosingMenu {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn panel_rows(&mut self, panel: &usize) -> Vec<PanelRow> {
        if *panel == 0 && self.button_rows { vec![PanelRow::Submenu("Button-only command".into(), Vec::new())] } else { Vec::new() }
    }

    fn tab_rows(&mut self, panel: &usize) -> Vec<PanelRow> {
        if *panel == 0 && self.tab_rows {
            vec![PanelRow::Submenu("Tab command".into(), Vec::new()), PanelRow::hidden(PanelRow::Submenu("Hidden tab command".into(), Vec::new()))]
        } else {
            Vec::new()
        }
    }

    fn dock_menu_close_only(&self, panel: &usize) -> bool {
        *panel == 0
    }
}

fn docked_closing_menu(button_rows: bool) -> Fixture {
    docked_closing_menu_with_tab_rows(button_rows, Rc::new(Cell::new(false)), Rc::new(Cell::new(None)))
}

fn docked_closing_menu_with_tab_rows(button_rows: bool, tab_rows: Rc<Cell<bool>>, reopen: Rc<Cell<Option<egui::Pos2>>>) -> Fixture {
    use craft_behavior::dock::PanelPlace;

    let dock = Node::dock(DockEdge::Start, vec![Column::new(vec![Group::new(vec![0usize, 1], 0)])]);
    let root = Node::split(Axis::X, SplitSize::FixedFirst(260.0), dock, Node::tabs(vec![2, 3], 0));
    let layout = Layout::new(Some(root), Vec::new());
    assert!(matches!(layout.place(&0), Some(PanelPlace::Dock { .. })), "the active tab uses the dock context path");
    let mut workspace = Arc::new(Workspace::new(layout));
    let specs = Tracked::new(Specs);
    let config = DockConfig::default().close_menu_items(false).panel_menu_always(true).tab_context_menu(true).tab_group_item(true);
    let mut fixture = Fixture::new(move |ui| {
        if let Some(at) = reopen.take() {
            craft_ui::docking::open_panel_menu(ui.ctx(), 0usize, at);
        }
        let mut panels = EmptyClosingMenu { button_rows, tab_rows: tab_rows.get() };
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, config.clone()).show(ui);
    });
    fixture.room(Vec2::new(1000.0, 600.0)).settle();
    fixture
}

fn closing_menu_buttons(fixture: &Fixture) -> Vec<Target> {
    fixture.by_role(Role::BUTTON).into_iter().filter(|button| fixture.tree().name_of(button.node) == Some("Panel Menu")).collect()
}

fn focus_closing_menu_active_tab(fixture: &mut Fixture) {
    for _ in 0..12 {
        if fixture.tree().name_of(fixture.tree().focused_key()) == Some("Panel 0") {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE).idle(1);
    }
    assert_eq!(fixture.tree().name_of(fixture.tree().focused_key()), Some("Panel 0"));
}

#[trial]
fn an_empty_closing_menu_has_no_button_or_context_popup() {
    let mut fixture = docked_closing_menu(false);
    let buttons = closing_menu_buttons(&fixture);
    assert_eq!(buttons.len(), 1, "only the adjacent group has a menu");
    let tab = fixture.by_label("Panel 0").expect("the empty-menu tab");
    right_click(&mut fixture, &tab);
    assert!(fixture.by_role(Role::MENU).is_empty(), "right click opens no empty menu");
    focus_closing_menu_active_tab(&mut fixture);
    fixture.key(Key::F10, Modifiers::SHIFT).idle(3);
    assert!(fixture.by_role(Role::MENU).is_empty(), "keyboard opens no empty menu");
    fixture.click(&buttons[0]).idle(3);
    assert!(fixture.by_label("Float").is_some(), "the adjacent group keeps its normal menu");
    assert!(fixture.by_label("Tab Group").is_some(), "the adjacent group keeps explicitly enabled navigation");
}

#[trial]
fn an_inactive_tab_opens_its_own_context_menu_when_the_active_tab_has_no_rows() {
    for keyboard in [false, true] {
        let mut fixture = docked_closing_menu(false);
        assert_eq!(closing_menu_buttons(&fixture).len(), 1, "the active dock tab has no menu button");
        if keyboard {
            focus_closing_menu_active_tab(&mut fixture);
            fixture.key(Key::ArrowRight, Modifiers::NONE).idle(1);
            assert_eq!(fixture.tree().name_of(fixture.tree().focused_key()), Some("Panel 1"));
            assert_eq!(closing_menu_buttons(&fixture).len(), 1, "focusing the neighbor leaves the empty-menu tab active");
            fixture.key(Key::F10, Modifiers::SHIFT).idle(3);
        } else {
            let tab = fixture.by_label("Panel 1").expect("the inactive tab");
            right_click(&mut fixture, &tab);
        }
        assert!(fixture.by_label("Collapse to Icons").is_some(), "the requested tab supplies its own menu rows");
        assert!(fixture.by_label("Auto-Collapse Iconic Panels").is_some(), "the regular tab keeps its management rows");
        assert!(fixture.by_label("Tab Group").is_none(), "the tab menu excludes button-menu navigation");
        fixture.key(Key::Escape, Modifiers::NONE).idle(3);
        assert!(fixture.by_role(Role::MENU).is_empty(), "Escape closes the popup");
        assert_eq!(closing_menu_buttons(&fixture).len(), 2, "the requested tab became active");
    }
}

#[trial]
fn an_empty_dock_tab_context_does_not_open_the_button_menu() {
    let requested = Rc::new(Cell::new(None));
    let mut fixture = docked_closing_menu_with_tab_rows(true, Rc::new(Cell::new(false)), Rc::clone(&requested));
    let tab = fixture.by_label("Panel 0").expect("the empty dock tab");
    right_click(&mut fixture, &tab);
    assert!(fixture.by_role(Role::MENU).is_empty(), "the pointer does not fall back to button rows");
    focus_closing_menu_active_tab(&mut fixture);
    fixture.key(Key::F10, Modifiers::SHIFT).idle(3);
    assert!(fixture.by_role(Role::MENU).is_empty(), "the keyboard does not fall back to button rows");
    requested.set(Some(tab.center()));
    fixture.idle(3);
    assert!(fixture.by_role(Role::MENU).is_empty(), "the host context request does not fall back to button rows");
    let separator = fixture.by_label("Panel 2").expect("a tab in the adjacent group").rect.left();
    let button =
        closing_menu_buttons(&fixture).into_iter().find(|button| button.rect.center().x < separator).expect("the docked panel's own menu button");
    fixture.click(&button).idle(3);
    assert!(fixture.by_label("Button-only command").is_some(), "the button still opens its host command");
    assert!(fixture.by_label("Tab Group").is_none(), "the close-only button menu excludes dock navigation");
}

#[trial]
fn when_a_dock_tab_menu_loses_its_rows_the_next_opening_hides_rows_again() {
    let show_tab_rows = Rc::new(Cell::new(true));
    let reopen = Rc::new(Cell::new(None));
    let mut fixture = docked_closing_menu_with_tab_rows(false, Rc::clone(&show_tab_rows), Rc::clone(&reopen));
    let tab = fixture.by_label("Panel 0").expect("the close-only dock tab");
    right_click(&mut fixture, &tab);
    assert!(menu_row(&fixture, "Hidden tab command").is_none(), "the first opening hides the command");
    let show = menu_row(&fixture, "Show All Menu Items").expect("the tab menu offers Show All Menu Items");
    fixture.click(&show).idle(3);
    assert!(menu_row(&fixture, "Hidden tab command").is_some(), "Show All reveals the hidden command");

    show_tab_rows.set(false);
    fixture.idle(3);
    assert!(fixture.by_role(Role::MENU).is_empty(), "losing the last tab row closes the menu");

    // Request the next opening before the group runs in the very pass that restores its tab rows.
    // A separate closed pass with rows would clear stale menu state and miss the empty-menu path.
    show_tab_rows.set(true);
    reopen.set(Some(tab.center()));
    fixture.idle(3);
    assert!(menu_row(&fixture, "Show All Menu Items").is_some(), "the reopened menu offers Show All again");
    assert!(menu_row(&fixture, "Hidden tab command").is_none(), "the emptied menu did not retain its transient Show All state");
}
