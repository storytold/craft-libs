//! `DockConfig::rail_active_look` marks the open panel's icon on a docked column's rail only: a floating window's icons
//! keep the look around the dock, as the other dock-only rail settings do.

use craft_behavior::Axis;
use craft_behavior::dock::{Column, DockEdge, Floating, Group, Layout, Node, Permissions, SplitSize, Workspace, node_at};
use craft_ui::buttons::ActiveLook;
use craft_ui::contract::{Bind, BodyCx, PlainData, Role, Show as _, Tracked};
use craft_ui::display::Text;
use craft_ui::docking::{DockConfig, DockPanels, IconicMode, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

#[derive(PlainData)]
struct Sides;

impl PanelSpecs<u32> for Sides {
    fn spec(&self, panel: &u32) -> PanelSpec {
        PanelSpec::new(match panel {
            10 => "Alpha",
            11 => "Beta",
            _ => "Canvas",
        })
    }
}

impl DockPanels<u32> for Sides {
    fn body(&mut self, panel: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        match panel {
            10 => Text::new("Alpha body").show(ui),
            11 => Text::new("Beta body").show(ui),
            _ => return,
        };
    }
}

/// A rail dock at the end holding Alpha, collapsed to icons, and a floating window holding Beta, collapsed to icons too,
/// under the inverted rail look; `inverse` takes the theme's `surface.inverse`.
fn dock(inverse: Rc<Cell<Color32>>) -> Fixture {
    let side = Column::new(vec![Group::new(vec![10], 0)]).with_iconic(true);
    let root = Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, vec![side]));
    let window = Floating::new(
        100,
        Column::new(vec![Group::new(vec![11], 0)]).with_iconic(true),
        Rect::from_min_size(Pos2::new(60.0, 60.0), Vec2::new(48.0, 200.0)),
    );
    let held = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), vec![window])))));
    let specs = Tracked::new(Sides);
    Fixture::new(move |ui| {
        let [r, g, b, a] = Env::of(ui).tokens.tokens().color.surface.inverse.0;
        inverse.set(Color32::from_rgba_unmultiplied(r, g, b, a));
        let mut workspace = Arc::clone(&held.borrow());
        let config = DockConfig::default().iconic_mode(IconicMode::Rail).rail_active_look(ActiveLook::Inverted);
        let out = DockArea::new("Rail look", Bind::given(Arc::clone(&workspace)), &specs, &mut Sides, config).show(ui);
        for action in out.actions {
            drop(Arc::make_mut(&mut workspace).apply(action, false, |_: &u32| Permissions::ALL));
        }
        *held.borrow_mut() = workspace;
    })
}

/// Whether a rect filled with `fill` covers the middle of the icon button named `name`, after a click on it.
fn opened_on(fixture: &mut Fixture, name: &str, fill: Color32) -> bool {
    let find = |fixture: &Fixture| {
        let tree = fixture.tree();
        fixture
            .by_role(Role::BUTTON)
            .into_iter()
            .find(|button| craft_ui::testing::access::name(tree, button.node) == Some(name))
            .unwrap_or_else(|| panic!("the {name} icon shows"))
    };
    let icon = find(fixture);
    fixture.click(&icon).settle();
    let at = find(fixture).rect.center();
    fixture.frame_shapes().iter().any(|shape| matches!(shape, egui::Shape::Rect(rect) if rect.fill == fill && rect.rect.contains(at)))
}

#[trial]
fn the_inverted_rail_look_marks_the_docked_rail_and_leaves_a_floating_windows_icons_alone() {
    let inverse = Rc::new(Cell::new(Color32::TRANSPARENT));
    let mut fixture = dock(Rc::clone(&inverse));
    fixture.room(Vec2::new(900.0, 500.0)).settle();
    assert!(opened_on(&mut fixture, "Alpha", inverse.get()), "the docked rail's open panel lies on the inverse tile");

    let mut fixture = dock(Rc::clone(&inverse));
    fixture.room(Vec2::new(900.0, 500.0)).settle();
    assert!(!opened_on(&mut fixture, "Beta", inverse.get()), "the floating window's open icon keeps the dock's look");
}

/// A rail dock at the end holding Alpha, expanded beside its rail of icons.
fn railed(held: Rc<RefCell<Arc<Workspace<u32>>>>) -> Fixture {
    let specs = Tracked::new(Sides);
    Fixture::new(move |ui| {
        let mut workspace = Arc::clone(&held.borrow());
        let config = DockConfig::default().iconic_mode(IconicMode::Rail);
        let out = DockArea::new("Rail beside", Bind::given(Arc::clone(&workspace)), &specs, &mut Sides, config).show(ui);
        for action in out.actions {
            drop(Arc::make_mut(&mut workspace).apply(action, false, |_: &u32| Permissions::ALL));
        }
        *held.borrow_mut() = workspace;
    })
}

/// An expanded column with its rail beside it shows one double arrow, the rail's, and it collapses the column; the
/// column's own bar shows none, so two arrows never stand side by side.
#[trial]
fn a_column_with_its_rail_beside_it_shows_one_collapse_arrow() {
    let side = Column::new(vec![Group::new(vec![10], 0)]);
    let root = Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, vec![side]));
    let held = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), vec![])))));
    let mut fixture = railed(held.clone());
    fixture.room(Vec2::new(900.0, 600.0)).settle();
    let collapse = |fixture: &Fixture| {
        let tree = fixture.tree();
        fixture
            .by_role(Role::BUTTON)
            .into_iter()
            .filter(|button| craft_ui::testing::access::name(tree, button.node) == Some("Collapse column to icons"))
            .collect::<Vec<_>>()
    };
    let arrows = collapse(&fixture);
    assert_eq!(arrows.len(), 1, "one double arrow collapses the column: {:?}", arrows.iter().map(|arrow| arrow.rect).collect::<Vec<_>>());
    // The column's own bar is the band that moves the column, inward of the rail's on the arrow's line. With no arrow
    // of its own it keeps no square for one: it reaches the rail's band.
    let bands = {
        let tree = fixture.tree();
        fixture
            .by_role(Role::BUTTON)
            .into_iter()
            .filter(|button| craft_ui::testing::access::name(tree, button.node) == Some("Move panel column"))
            .map(|button| button.rect)
            .collect::<Vec<_>>()
    };
    let rail = *bands.iter().find(|band| band.x_range().contains(arrows[0].rect.left())).expect("the rail's band beside its arrow");
    let column = *bands.iter().find(|band| band.right() <= rail.left() + 0.5).expect("the column's own bar, inward of the rail");
    assert!(rail.left() - column.right() < 0.5, "the column's bar reaches the rail: {column:?}, {rail:?}");
    // Its menu still offers the collapse, from its end next to the rail, where its arrow's square was.
    let bar = egui::Pos2::new(column.right() - 2.0, column.center().y);
    let button = |pressed| egui::Event::PointerButton { pos: bar, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE };
    fixture.frame(vec![egui::Event::PointerMoved(bar)]).frame(vec![button(true)]).frame(vec![button(false)]).idle(1);
    let tree = fixture.tree();
    let offered =
        fixture.by_role(Role::MENU_ITEM).into_iter().any(|row| craft_ui::testing::access::name(tree, row.node) == Some("Collapse column to icons"));
    assert!(offered, "the column's menu still offers the collapse");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    fixture.click(&arrows[0]).settle();
    let workspace = Arc::clone(&held.borrow());
    let layout = workspace.layout();
    let path = layout.dock_path(DockEdge::End).expect("the layout has an end dock");
    let iconic = match node_at(layout.root.as_ref().expect("a root"), &path) {
        Some(Node::Dock { columns, .. }) => columns[0].iconic,
        other => panic!("{other:?}"),
    };
    assert!(iconic, "the arrow collapses the column to icons");
}
