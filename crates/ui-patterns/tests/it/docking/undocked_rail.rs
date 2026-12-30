//! A toolbar that leaves the bottom of the window, or a group of plain panels, takes up its grid's steps again: its
//! column shows the double arrow, is as wide as whole steps and, floating, as tall as its tools.

use craft_behavior::Axis;
use craft_behavior::dock::{Action, Column, DockEdge, Floating, Group, Layout, Node, Permissions, SplitSize, Target, Workspace};
use craft_ui::contract::{Bind, BodyCx, Pad, PlainData, Role, Tracked};
use craft_ui::docking::{
    DockCommands, DockConfig, DockGrid, DockPanels, DockSource, DragUnit, GroupAt, GroupDrag, HidePanels, PanelKey, PanelSpec, PanelSpecs,
    SourceKind, native,
};
use craft_ui::menu::PanelRow;
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::commands::CommandRef;
use craft_ui::runtime::drag::{self, DropMark};
use craft_ui::runtime::env::{BodyMode, Label, RevealEdge, ShellCx, ShellEntry, WindowKey};
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui_test_kit::windows::Windows;
use egui::{Event, Id, Pos2, Rect, Ui, UiBuilder, Vec2, ViewportInfo};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::Arc;

const CANVAS: usize = 1;
const RAIL: usize = 2;
const PLAIN: usize = 3;
/// A second toolbar, which the dock shows itself.
const OPTIONS: usize = 4;
/// A third toolbar, whose body in the dock's own group is as tall as the rail's tools at one step and at two.
const TALL: usize = 5;

const ROOM: Vec2 = Vec2::new(900.0, 700.0);

/// The rail's tools and the height of a row of them. One column of them is taller than a panel floats at by default
/// and shorter than the room.
const TOOLS: u16 = 14;
const ROW: f32 = 36.0;

/// A float size of the rail's own that fits none of its steps.
const OWN: Vec2 = Vec2::new(333.0, 222.0);

fn grid() -> DockGrid {
    DockGrid::new(40.0, 32.0, TOOLS)
}

/// The height of the rail's rows at `width`.
fn rows(width: f32) -> f32 {
    f32::from(TOOLS.div_ceil(grid().steps_within(width))) * ROW
}

/// The panels, with the rail's window compact (`compact`) or kept in the app window (`kept`), and the second toolbar on a
/// grid of wider columns than the rail's (`wide_options`).
#[derive(Clone, Copy, Default, PlainData)]
struct Specs {
    compact: bool,
    kept: bool,
    wide_options: bool,
}

impl PanelSpecs<usize> for Specs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        match *panel {
            CANVAS => PanelSpec::new("Canvas").canvas(),
            RAIL => {
                let rail = PanelSpec::new("Toolbar").grid(grid()).float_size(OWN).allow_native(!self.kept);
                if self.compact { rail.compact_window() } else { rail }
            }
            OPTIONS => PanelSpec::new("Options").grid(if self.wide_options { DockGrid::new(100.0, 90.0, TOOLS) } else { grid() }),
            TALL => PanelSpec::new("Tall").grid(grid()).body_pad(Pad::None),
            _ => PanelSpec::new("Plain"),
        }
    }

    fn permissions(&self, panel: &usize) -> Permissions {
        match *panel {
            // A drop on the canvas takes no place there, so it floats.
            CANVAS => Permissions::PROTECTED,
            RAIL => Permissions::ALL.collapses(false),
            _ => Permissions::ALL,
        }
    }
}

/// Shows the rail as the host's own view and records its rect and the ids its passes see in the plain panel; leaves
/// every other group to the dock.
struct Panels {
    view: Rc<Cell<Rect>>,
    ids: Rc<RefCell<HashSet<Id>>>,
}

impl DockPanels<usize> for Panels {
    fn body(&mut self, panel: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        match *panel {
            PLAIN => {
                self.ids.borrow_mut().insert(ui.unique_id());
            }
            TALL => {
                let (one, two) = (grid().width(1), grid().width(2));
                let steps = if ui.available_width() < 0.5 * (one + two) { one } else { two };
                ui.allocate_space(Vec2::new(ui.available_width(), rows(steps)));
            }
            _ => {}
        }
    }

    /// Shown with `DockConfig::tab_context_menu` only.
    fn tab_rows(&mut self, _: &usize) -> Vec<PanelRow> {
        vec![
            PanelRow::Labelled(Label::from("Host Float"), CommandRef::from(DockCommands::FloatPanel)),
            PanelRow::Labelled(Label::from("Host Float Group"), CommandRef::from(DockCommands::FloatGroup)),
        ]
    }

    fn group_view(&mut self, panels: &[usize], _: usize, _: &mut Ui, at: GroupAt, _: &mut BodyCx<'_>) -> Option<f32> {
        if panels != [RAIL] {
            return None;
        }
        match at {
            GroupAt::Measure(width) => Some(rows(width)),
            GroupAt::Show(rect) => {
                self.view.set(rect);
                Some(rect.height())
            }
        }
    }
}

struct Bed {
    fixture: Fixture,
    workspace: Rc<RefCell<Arc<Workspace<usize>>>>,
    /// The actions the dock reported, for a host that applies them itself.
    actions: Rc<RefCell<Vec<Action<usize>>>>,
    sources: Rc<RefCell<Vec<DockSource<usize>>>>,
    view: Rc<Cell<Rect>>,
    ids: Rc<RefCell<HashSet<Id>>>,
}

fn bed(layout: Layout<usize>) -> Bed {
    bed_with(layout, DockConfig::default())
}

fn bed_with(layout: Layout<usize>, config: DockConfig) -> Bed {
    bed_of(layout, config, Specs::default())
}

fn bed_of(layout: Layout<usize>, config: DockConfig, specs: Specs) -> Bed {
    bed_hiding(None, layout, config, specs)
}

/// The bed of a host that hides `hidden`.
fn bed_hiding(hidden: Option<usize>, layout: Layout<usize>, config: DockConfig, specs: Specs) -> Bed {
    bed_opening(None, hidden, layout, config, specs)
}

/// The bed of a host that hides `hidden` and holds the flyout of `open` open; without one the dock keeps its own flyout.
fn bed_opening(open: Option<usize>, hidden: Option<usize>, layout: Layout<usize>, config: DockConfig, specs: Specs) -> Bed {
    let keep: BTreeSet<_> = [CANVAS, RAIL, PLAIN, OPTIONS, TALL].iter().filter(|panel| Some(**panel) != hidden).map(PanelKey::of).collect();
    let keep = Tracked::new(keep);
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout))));
    let actions: Rc<RefCell<Vec<Action<usize>>>> = Rc::default();
    let sources: Rc<RefCell<Vec<DockSource<usize>>>> = Rc::default();
    let view = Rc::new(Cell::new(Rect::NOTHING));
    let (held, taken, found, shown) = (Rc::clone(&workspace), Rc::clone(&actions), Rc::clone(&sources), Rc::clone(&view));
    let ids = Rc::default();
    let seen = Rc::clone(&ids);
    let specs = Tracked::new(specs);
    let mut flyout = open;
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow().clone();
        let mut panels = Panels { view: Rc::clone(&shown), ids: Rc::clone(&seen) };
        let hide = if hidden.is_some() { HidePanels::Except(&keep) } else { HidePanels::None };
        let area = DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, config.clone()).hide(hide);
        let area = if open.is_some() { area.flyout(Bind::bound(&mut flyout)) } else { area };
        let out = area.show(ui);
        *held.borrow_mut() = workspace;
        taken.borrow_mut().extend(out.actions);
        *found.borrow_mut() = out.sources;
    });
    fixture.room(ROOM).settle();
    Bed { fixture, workspace, actions, sources, view, ids }
}

/// The canvas over a bottom frame of `bottom`.
fn over(bottom: Vec<usize>) -> Node<usize> {
    Node::split(Axis::Y, SplitSize::FixedSecond(160.0), Node::tabs(vec![CANVAS], 0), Node::tabs(bottom, 0))
}

/// The canvas with `column` docked at its end side.
fn beside(column: Column<usize>) -> Node<usize> {
    Node::split(Axis::X, SplitSize::FixedSecond(300.0), Node::tabs(vec![CANVAS], 0), Node::dock(DockEdge::End, vec![column]))
}

fn floating_rail(steps: Option<u16>) -> Floating<usize> {
    let column = Column::new(vec![Group::new(vec![RAIL], 0)]);
    let column = match steps {
        Some(steps) => column.with_steps(steps),
        None => column,
    };
    Floating::new(100, column, Rect::from_min_size(Pos2::new(300.0, 80.0), Vec2::new(grid().width(1), 420.0)))
}

impl Bed {
    /// The middle of the source of `kind`, where a drag of it starts.
    fn source(&self, kind: &SourceKind<usize>) -> Pos2 {
        let sources = self.sources.borrow();
        sources.iter().find(|source| source.kind == *kind).unwrap_or_else(|| panic!("the dock shows {kind:?}")).rect.center()
    }

    /// Drags the rail by its grip to `to` and drops it there.
    fn drop_rail(&mut self, to: Pos2) {
        let from = self.source(&SourceKind::GroupBar(RAIL));
        self.fixture.drag_at(from, to - from).settle();
    }

    fn layout(&self) -> Layout<usize> {
        self.workspace.borrow().layout().clone()
    }

    /// The rail's column, docked or floating.
    fn column(&self) -> Column<usize> {
        let layout = self.layout();
        let place = layout.place(&RAIL).expect("the rail is in the layout");
        layout.column(&place).expect("the rail is in a column").clone()
    }

    /// The rect of the rail's window.
    fn window(&self) -> Rect {
        self.layout().floating.iter().find(|window| window.contains(&RAIL)).expect("the rail floats").rect
    }

    /// Asserts that the action that floated the toolbar `floated` opens its window one step wide. The column's steps set
    /// the window's width in the frames after, whatever it opened at.
    fn assert_opened_one_step_wide(&self, floated: usize) {
        let actions = self.actions.borrow();
        let opened = actions.iter().find_map(|action| match action {
            Action::Float { panel, rect, .. } if *panel == floated => Some(*rect),
            _ => None,
        });
        let opened = opened.expect("the dock reports the float");
        assert!((opened.width() - grid().width(1)).abs() <= 1.0, "the window opens ({opened:?}) one step wide");
    }

    /// Asserts that the rail's window is `steps` steps wide and ends where its tools do.
    fn assert_fits(&self, steps: u16) {
        let (window, view) = (self.window(), self.view.get());
        assert_eq!(self.column().steps, Some(steps), "the rail's column has its steps");
        assert!((view.width() - grid().width(steps)).abs() <= 0.5, "the rail ({view:?}) is {steps} steps wide");
        assert!((view.height() - rows(view.width())).abs() <= 0.5, "the rail ({view:?}) shows every row and no blank room");
        assert!((window.bottom() - view.bottom()).abs() <= 1.0, "the window ({window:?}) ends with its rail ({view:?})");
    }
}

/// A floating toolbar docked at the bottom of the window and dragged out again is a toolbar as before: one step wide
/// and as tall as its tools, under the pointer, with its double arrow, and a drag of its edge takes whole steps.
#[trial]
fn a_toolbar_dragged_out_of_the_bottom_fits_its_tools_and_resizes_by_steps() {
    let mut bed = bed(Layout::new(Some(Node::tabs(vec![CANVAS], 0)), vec![floating_rail(Some(1))]));
    bed.assert_fits(1);
    bed.drop_rail(Pos2::new(ROOM.x * 0.5, ROOM.y - 3.0));
    assert!(bed.layout().floating.is_empty(), "the toolbar docks at the bottom");
    assert!(bed.view.get().width() > grid().width(TOOLS), "it is as wide as the window there");

    // High enough that the window at one step keeps clear of the room's bottom.
    let at = Pos2::new(500.0, 150.0);
    bed.drop_rail(at);
    bed.assert_fits(1);
    assert!(bed.window().x_range().contains(at.x), "the window ({:?}) opens under the pointer ({at:?})", bed.window());
    assert!(bed.fixture.by_label("Show in two columns").is_some(), "the window shows the double arrow");

    let window = bed.window();
    let edge = Pos2::new(window.right(), window.center().y);
    bed.fixture.drag_at(edge, Vec2::new(1.5 * (grid().width(2) - grid().width(1)), 0.0)).settle();
    bed.assert_fits(2);
    // The fewest steps whose tools fit the height: one again only once the window has room for all of its rows.
    let taller = rows(grid().width(1)) - rows(grid().width(2));
    let window = bed.window();
    bed.fixture.drag_at(window.center_bottom(), Vec2::new(0.0, 0.5 * taller)).settle();
    bed.assert_fits(2);
    let window = bed.window();
    bed.fixture.drag_at(window.center_bottom(), Vec2::new(0.0, taller + 4.0)).settle();
    bed.assert_fits(1);
}

/// The outline a drag of a docked toolbar shows is the window the drop opens.
#[trial]
fn the_outline_of_a_toolbar_dragged_out_of_the_bottom_is_its_window() {
    let mut bed = bed(Layout::new(Some(over(vec![RAIL])), Vec::new()));
    let (from, to) = (bed.source(&SourceKind::GroupBar(RAIL)), Pos2::new(500.0, 250.0));
    bed.fixture.drag_hold_at(from, to - from);
    let Some(DropMark::Region { area: mark, .. }) = drag::mark(bed.fixture.ctx()) else { panic!("the dock takes the drop with an outline") };
    bed.fixture.release_at(to).settle();
    let window = bed.window();
    assert!((mark.min - window.min).length() <= 1.0, "the outline ({mark:?}) starts where the window ({window:?}) does");
    assert!((mark.max - window.max).length() <= 1.0, "the outline ({mark:?}) ends where the window ({window:?}) does");
}

/// A toolbar too tall for the area at one step opens at the fewest steps that show all its tools there, in the outline
/// and in its window.
#[trial]
fn a_toolbar_taller_than_the_area_opens_at_the_steps_that_fit() {
    let mut bed = bed(Layout::new(Some(over(vec![RAIL])), Vec::new()));
    let short = Vec2::new(ROOM.x, rows(grid().width(1)));
    bed.fixture.room(short).settle();
    let (from, to) = (bed.source(&SourceKind::GroupBar(RAIL)), Pos2::new(500.0, 150.0));
    bed.fixture.drag_hold_at(from, to - from);
    let Some(DropMark::Region { area: mark, .. }) = drag::mark(bed.fixture.ctx()) else { panic!("the dock takes the drop with an outline") };
    bed.fixture.release_at(to).settle();
    bed.assert_fits(2);
    let window = bed.window();
    assert!(window.bottom() <= short.y + 0.5, "every tool is inside the area: {window:?}");
    assert!((mark.size() - window.size()).length() <= 1.0, "the outline ({mark:?}) is as large as the window ({window:?})");
}

/// A compact window draws no rule under its title row: a toolbar whose window at one step is exactly as tall as the area
/// opens at one step, in an outline as tall as that window.
#[trial]
fn a_compact_toolbar_opens_at_the_steps_its_own_window_has_room_for() {
    let undocked = |room: Vec2| {
        let specs = Specs { compact: true, ..Specs::default() };
        let mut bed = bed_of(Layout::new(Some(over(vec![RAIL])), Vec::new()), DockConfig::default(), specs);
        bed.fixture.room(room).settle();
        let (from, to) = (bed.source(&SourceKind::GroupBar(RAIL)), Pos2::new(500.0, 150.0));
        bed.fixture.drag_hold_at(from, to - from);
        let Some(DropMark::Region { area: mark, .. }) = drag::mark(bed.fixture.ctx()) else { panic!("the dock takes the drop with an outline") };
        bed.fixture.release_at(to).settle();
        bed.assert_fits(1);
        (mark, bed.window())
    };
    let (_, window) = undocked(ROOM);
    let (mark, window) = undocked(Vec2::new(ROOM.x, window.height()));
    assert!((mark.height() - window.height()).abs() < 0.5, "the outline ({mark:?}) is as tall as the window ({window:?})");
}

/// A toolbar the host hides in the rail's group, which asks for no compact window, decides nothing about the rail's
/// window: the outline has the compact chrome and the rail's height, as the window does.
#[trial]
fn a_hidden_toolbar_changes_nothing_in_the_outline_of_its_group() {
    let layout = Layout::new(Some(over(vec![RAIL, OPTIONS])), Vec::new());
    let mut bed = bed_hiding(Some(OPTIONS), layout, DockConfig::default(), Specs { compact: true, ..Specs::default() });
    let grip = bed.sources.borrow().iter().find(|source| source.kind == SourceKind::GroupBar(RAIL)).map(|source| source.rect.center());
    let (from, to) = (grip.expect("the dock shows the rail's grip"), Pos2::new(500.0, 150.0));
    bed.fixture.drag_hold_at(from, to - from);
    let Some(DropMark::Region { area: mark, .. }) = drag::mark(bed.fixture.ctx()) else { panic!("the dock takes the drop with an outline") };
    bed.fixture.release_at(to).settle();
    let layout = bed.layout();
    assert!(layout.floating.iter().any(|window| window.contains(&RAIL) && window.contains(&OPTIONS)), "the group floats whole");
    let view = bed.view.get();
    assert!((view.height() - rows(grid().width(1))).abs() < 0.5, "the rail ({view:?}) shows every row of one step");
    assert!((mark.bottom() - view.bottom()).abs() < 0.5, "the outline ({mark:?}) ends with the tools ({view:?})");
}

/// A rail behind a hidden toolbar of another grid, first in its group, opens at the steps the rail was measured at: the
/// hidden toolbar's column widths decide nothing.
#[trial]
fn a_hidden_toolbar_of_another_grid_leaves_the_rail_its_steps() {
    let layout = Layout::new(Some(over(vec![OPTIONS, RAIL])), Vec::new());
    let specs = Specs { wide_options: true, ..Specs::default() };
    let mut bed = bed_hiding(Some(OPTIONS), layout, DockConfig::default(), specs);
    bed.fixture.room(Vec2::new(ROOM.x, rows(grid().width(1)))).settle();
    bed.drop_rail(Pos2::new(500.0, 150.0));
    let layout = bed.layout();
    assert!(layout.floating.iter().any(|window| window.contains(&RAIL) && window.contains(&OPTIONS)), "the group floats whole");
    bed.assert_fits(2);
}

/// After Shift+Tab a revealed dock shows its panels whole, and a floating window only those the host keeps. A group
/// dragged out of that dock is measured by the panel its window shows: the outline is as large as the kept rail, not as
/// wide as the toolbar of another grid that hides again.
#[trial]
fn a_group_dragged_out_of_a_revealed_dock_has_the_size_of_the_rail_that_stays() {
    let groups = vec![Group::new(vec![OPTIONS, RAIL], 1), Group::new(vec![PLAIN], 0)];
    let layout = Layout::new(Some(beside(Column::new(groups).with_width(300.0))), Vec::new());
    let specs = Specs { wide_options: true, ..Specs::default() };
    let mut bed = bed_hiding(Some(OPTIONS), layout, DockConfig::default(), specs);
    let shell = ShellCx::detached(WindowKey::main(), BodyMode::Normal, Rect::from_min_size(Pos2::ZERO, ROOM));
    let revealed = shell.with_panels_hidden(true).with_edge_reveal(RevealEdge::End, true);
    bed.fixture.root_value(ShellEntry(Some(revealed))).settle();
    // The bar of the group is named by its first panel, so the revealed dock shows the hidden toolbar.
    let (from, to) = (bed.source(&SourceKind::GroupBar(OPTIONS)), Pos2::new(300.0, 150.0));
    bed.fixture.drag_hold_at(from, to - from);
    let Some(DropMark::Region { area: mark, .. }) = drag::mark(bed.fixture.ctx()) else { panic!("the dock takes the drop with an outline") };
    bed.fixture.release_at(to).settle();
    assert!(bed.layout().floating.iter().any(|window| window.contains(&RAIL) && window.contains(&OPTIONS)), "the group floats whole");
    assert_eq!(bed.column().steps, Some(1));
    let view = bed.view.get();
    assert!((view.height() - rows(grid().width(1))).abs() < 0.5, "the rail ({view:?}) shows every row of one step");
    assert!((mark.width() - grid().width(1)).abs() <= 1.0, "the outline ({mark:?}) is one step of the rail wide");
    assert!((mark.bottom() - view.bottom()).abs() <= 1.0, "the outline ({mark:?}) ends with the tools ({view:?})");
}

/// A group dragged out of a flyout is measured with the tab the flyout shows, not the one its collapsed column has
/// selected: a tall toolbar the host opened floats at the two steps it needs in this area.
#[trial]
fn a_group_dragged_out_of_a_flyout_opens_at_the_steps_of_its_shown_tab() {
    let groups = vec![Group::new(vec![OPTIONS, TALL], 0), Group::new(vec![PLAIN], 0)];
    let layout = Layout::new(Some(beside(Column::new(groups).with_width(300.0).with_iconic(true))), Vec::new());
    let mut bed = bed_opening(Some(TALL), None, layout, DockConfig::default(), Specs::default());
    bed.fixture.room(Vec2::new(ROOM.x, rows(grid().width(1)))).settle();
    let tabs = bed.fixture.by_role(Role::TAB);
    let tab = tabs.into_iter().find(|tab| bed.fixture.tree().name_of(tab.node) == Some("Tall")).expect("the flyout shows the tab").rect;
    // The band beside the tabs drags the group.
    let (from, to) = (tab.right_center() + Vec2::new(tab.height(), 0.0), Pos2::new(300.0, 150.0));
    bed.fixture.drag_hold_at(from, to - from);
    let Some(DropMark::Region { area: mark, .. }) = drag::mark(bed.fixture.ctx()) else { panic!("the dock takes the drop with an outline") };
    bed.fixture.release_at(to).settle();
    let layout = bed.layout();
    let window = layout.floating.iter().find(|window| window.contains(&TALL)).expect("the group floats");
    assert!(window.contains(&OPTIONS), "both tabs float together: {window:?}");
    assert_eq!(window.groups().first().and_then(Group::active_panel), Some(&TALL), "the window shows the flyout's tab");
    assert_eq!(window.column.steps, Some(2));
    assert!((mark.width() - grid().width(2)).abs() <= 1.0, "the outline ({mark:?}) is two steps wide");
}

/// A group floated from the menu of a tab behind the one its flyout shows is measured with that tab, which its window
/// shows: a tall toolbar floats at the two steps it needs in this area.
#[trial]
fn a_group_floated_from_a_tab_behind_in_a_flyout_opens_at_the_steps_of_that_tab() {
    let groups = vec![Group::new(vec![OPTIONS, TALL], 0), Group::new(vec![PLAIN], 0)];
    let layout = Layout::new(Some(beside(Column::new(groups).with_width(300.0).with_iconic(true))), Vec::new());
    let mut bed = bed_opening(Some(OPTIONS), None, layout, DockConfig::default().tab_context_menu(true), Specs::default());
    bed.fixture.room(Vec2::new(ROOM.x, rows(grid().width(1)))).settle();
    let tabs = bed.fixture.by_role(Role::TAB);
    let tab = tabs.into_iter().find(|tab| bed.fixture.tree().name_of(tab.node) == Some("Tall")).expect("the flyout shows the tab").center();
    bed.fixture.frame(vec![pointer::moved(tab)]).frame(vec![pointer::secondary(tab, true)]).frame(vec![pointer::secondary(tab, false)]).idle(3);
    let float = bed.fixture.by_label("Host Float Group").expect("the host's row");
    bed.fixture.click(&float).settle();
    let layout = bed.layout();
    let window = layout.floating.iter().find(|window| window.contains(&TALL)).expect("the group floats");
    assert!(window.contains(&OPTIONS), "both tabs float together: {window:?}");
    assert_eq!(window.groups().first().and_then(Group::active_panel), Some(&TALL), "the window shows the clicked tab");
    // The column's steps set the window's width in the frames after, whatever it opened at.
    let actions = bed.actions.borrow();
    let opened = actions.iter().find_map(|action| match action {
        Action::MoveGroup { to: Target::Float { rect, .. }, .. } => Some(*rect),
        _ => None,
    });
    let opened = opened.expect("the dock reports the float");
    assert!((opened.width() - grid().width(2)).abs() <= 1.0, "the window opens ({opened:?}) two steps wide");
}

/// Where the dock opens its windows as OS windows, the outline of a toolbar that keeps to the app window is as tall as
/// that window, with the band over its title row.
#[trial]
fn the_outline_of_a_toolbar_kept_in_the_app_window_is_its_window() {
    let windows = Windows::new();
    let main = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(800.0, 600.0));
    windows.root_info(ViewportInfo {
        focused: Some(true),
        inner_rect: Some(main),
        outer_rect: Some(main),
        native_pixels_per_point: Some(1.0),
        ..ViewportInfo::default()
    });
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(over(vec![RAIL])), Vec::new())));
    let specs = Tracked::new(Specs { kept: true, ..Specs::default() });
    let mut panels = Panels { view: Rc::new(Cell::new(Rect::NOTHING)), ids: Rc::default() };
    let mut sources = Vec::new();
    // One frame, and where the rail's grip shows in it.
    let mut frame = |events: Vec<Event>| {
        windows.frame(events, Vec::new(), |ui| {
            assert!(native::opens_os_windows(ui.ctx(), &DockConfig::default()), "the dock opens OS windows");
            sources = DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, DockConfig::default()).show(ui).sources;
        });
        sources.iter().find(|source| source.kind == SourceKind::GroupBar(RAIL)).map(|source| source.rect.center())
    };
    for _ in 0..3 {
        frame(Vec::new());
    }
    let from = frame(Vec::new()).expect("the dock shows the rail's grip");
    let to = Pos2::new(500.0, 150.0);
    frame(vec![pointer::moved(from)]);
    frame(vec![pointer::press(from)]);
    for step in 1..=4 {
        frame(vec![pointer::moved(from + (to - from) * (step as f32 / 4.0))]);
    }
    frame(Vec::new());
    let Some(DropMark::Region { area: mark, .. }) = drag::mark(&windows.ctx) else { panic!("the dock takes the drop with an outline") };
    frame(vec![pointer::release(to)]);
    for _ in 0..4 {
        frame(Vec::new());
    }
    let view = panels.view.get();
    let window = workspace.layout().floating.first().expect("the toolbar floats").rect;
    assert!((view.height() - rows(view.width())).abs() <= 0.5, "the rail ({view:?}) shows every row");
    assert!((mark.height() - window.height()).abs() <= 1.0, "the outline ({mark:?}) is as tall as the window ({window:?})");
    assert!((mark.bottom() - view.bottom()).abs() <= 1.0, "the outline ({mark:?}) ends with the tools ({view:?})");
}

/// The dock reports the steps after the move that needs them, so a host that applies the actions itself has them too.
#[trial]
fn the_steps_of_an_undocked_toolbar_are_reported_after_its_move() {
    let mut bed = bed(Layout::new(Some(over(vec![RAIL])), Vec::new()));
    let mut held = Workspace::new(bed.layout());
    bed.drop_rail(Pos2::new(500.0, 250.0));
    let actions = bed.actions.take();
    held.apply_all(actions, false, |_| Permissions::ALL).expect("the host takes the actions");
    let place = held.layout().place(&RAIL).expect("the toolbar floats");
    assert_eq!(held.layout().column(&place).expect("its window has a column").steps, Some(1));
}

/// A toolbar docked at the side out of the bottom frame has its steps there as well.
#[trial]
fn a_toolbar_moved_from_the_bottom_to_the_side_steps_there() {
    let mut bed = bed(Layout::new(Some(over(vec![RAIL])), Vec::new()));
    bed.drop_rail(Pos2::new(3.0, 250.0));
    assert!(bed.layout().dock_path(DockEdge::Start).is_some(), "the toolbar docks at the side");
    assert_eq!(bed.column().steps, Some(1));
    assert!((bed.view.get().width() - grid().width(1)).abs() <= 0.5, "the docked rail is one step wide: {:?}", bed.view.get());
}

/// A toolbar torn off a group it shares with a plain panel takes up its steps, and the group left behind stays as it
/// was; a group that still holds the plain panel takes none when it floats whole.
#[trial]
fn only_a_column_of_toolbars_takes_steps() {
    let mut torn = bed(Layout::new(Some(over(vec![PLAIN, RAIL])), Vec::new()));
    let (from, to) = (torn.source(&SourceKind::Tab(RAIL)), Pos2::new(500.0, 250.0));
    torn.fixture.drag_at(from, to - from).settle();
    torn.assert_fits(1);
    assert!(torn.window().x_range().contains(to.x), "the window ({:?}) opens under the pointer", torn.window());

    let mut whole = bed(Layout::new(Some(over(vec![PLAIN, RAIL])), Vec::new()));
    let from = whole.source(&SourceKind::GroupBar(PLAIN));
    whole.fixture.drag_at(from, to - from).settle();
    assert_eq!(whole.layout().floating.len(), 1, "the group floats");
    assert_eq!(whole.column().steps, None, "a column with a plain panel is sized by its width");
}

/// The Float command opens the toolbar's window at its steps too, as a drag does, before its own float size.
#[trial]
fn the_float_command_fits_a_toolbar_that_leaves_the_bottom() {
    let mut bed = bed(Layout::new(Some(over(vec![RAIL, PLAIN])), Vec::new()));
    let tab = bed.source(&SourceKind::Tab(RAIL));
    bed.fixture.frame(vec![pointer::moved(tab)]).frame(vec![pointer::secondary(tab, true)]).frame(vec![pointer::secondary(tab, false)]).idle(2);
    let float = bed.fixture.by_label("Float").expect("the tab menu's Float row");
    bed.fixture.click(&float).settle();
    bed.assert_opened_one_step_wide(RAIL);
    bed.assert_fits(1);
}

/// So does a Float command among the host's rows of the menu of the toolbar's tab, while the group shows another panel.
#[trial]
fn the_float_command_of_a_tab_behind_fits_a_toolbar_that_leaves_the_bottom() {
    let mut bed = bed_with(Layout::new(Some(over(vec![PLAIN, RAIL])), Vec::new()), DockConfig::default().tab_context_menu(true));
    let tab = bed.source(&SourceKind::Tab(RAIL));
    bed.fixture.frame(vec![pointer::moved(tab)]).frame(vec![pointer::secondary(tab, true)]).frame(vec![pointer::secondary(tab, false)]).idle(3);
    let float = bed.fixture.by_label("Host Float").expect("the host's row");
    bed.fixture.click(&float).settle();
    bed.assert_opened_one_step_wide(RAIL);
    bed.assert_fits(1);
}

/// A toolbar column the app set without steps keeps its width when one of its toolbars leaves it, and so does the
/// column the other gets.
#[trial]
fn a_toolbar_that_leaves_a_column_without_steps_changes_neither() {
    let groups = vec![Group::new(vec![RAIL], 0), Group::new(vec![OPTIONS], 0)];
    let rect = Rect::from_min_size(Pos2::new(100.0, 60.0), Vec2::new(200.0, 620.0));
    let mut bed = bed(Layout::new(Some(Node::tabs(vec![CANVAS], 0)), vec![Floating::new(100, Column::new(groups), rect)]));
    bed.drop_rail(Pos2::new(600.0, 300.0));
    let layout = bed.layout();
    assert_eq!(layout.floating.len(), 2, "the toolbar has a window of its own");
    assert!(layout.floating.iter().all(|window| window.column.steps.is_none()), "no window takes steps");
}

/// A toolbar left alone when the plain panel of its column is dragged away has not moved: it keeps the column's width.
#[trial]
fn a_toolbar_left_behind_keeps_its_width() {
    let groups = vec![Group::new(vec![OPTIONS], 0), Group::new(vec![PLAIN], 0)];
    let mut bed = bed(Layout::new(Some(beside(Column::new(groups).with_width(300.0))), Vec::new()));
    let from = bed.source(&SourceKind::GroupBar(PLAIN));
    bed.fixture.drag_at(from, Pos2::new(300.0, 300.0) - from).settle();
    let layout = bed.layout();
    assert!(layout.floating.iter().any(|window| window.contains(&PLAIN)), "the plain panel floats");
    let place = layout.place(&OPTIONS).expect("the toolbar stays");
    let column = layout.column(&place).expect("in its column");
    assert_eq!((column.width, column.steps), (Some(300.0), None));
}

/// A toolbar dragged by its icon out of a collapsed column it shares opens under the pointer at its steps, not at the
/// size a panel floats at by default.
#[trial]
fn a_toolbar_dragged_by_its_icon_opens_at_its_steps() {
    let groups = vec![Group::new(vec![OPTIONS], 0), Group::new(vec![PLAIN], 0)];
    let mut bed = bed(Layout::new(Some(beside(Column::new(groups).with_iconic(true))), Vec::new()));
    let icon = bed.fixture.by_label("Options").expect("the toolbar's icon").rect.center();
    let to = Pos2::new(300.0, 300.0);
    bed.fixture.drag_hold_at(icon, to - icon);
    let Some(DropMark::Region { area: mark, .. }) = drag::mark(bed.fixture.ctx()) else { panic!("the dock takes the drop with an outline") };
    bed.fixture.release_at(to).settle();
    let layout = bed.layout();
    let window = layout.floating.iter().find(|window| window.contains(&OPTIONS)).expect("the toolbar floats");
    assert_eq!(window.column.steps, Some(1));
    assert!((mark.width() - grid().width(1)).abs() <= 1.0, "the outline ({mark:?}) is one step wide");
    assert!(window.rect.x_range().contains(to.x), "the window ({:?}) opens under the pointer ({to:?})", window.rect);
}

/// The Float button of a toolbar's flyout opens its window at its steps too, not at the flyout's width.
#[trial]
fn a_flyouts_float_button_opens_a_toolbar_at_its_steps() {
    float_from_a_flyout(None);
}

/// It does so where the host hides the column's other panel, which leaves the toolbar alone in the collapsed column.
#[trial]
fn a_flyouts_float_button_opens_a_toolbar_beside_a_hidden_panel_at_its_steps() {
    float_from_a_flyout(Some(PLAIN));
}

/// Floats a toolbar with its flyout's button out of the collapsed column it shares with a plain panel, while the host
/// hides `hidden`.
#[track_caller]
fn float_from_a_flyout(hidden: Option<usize>) {
    let groups = vec![Group::new(vec![OPTIONS], 0), Group::new(vec![PLAIN], 0)];
    let layout = Layout::new(Some(beside(Column::new(groups).with_iconic(true))), Vec::new());
    let mut bed = bed_hiding(hidden, layout, DockConfig::default().flyout_float_button(true), Specs::default());
    let icon = bed.fixture.by_label("Options").expect("the toolbar's icon");
    bed.fixture.click(&icon).settle();
    let float = bed.fixture.by_label("Float").expect("the flyout's Float button");
    bed.fixture.click(&float).settle();
    bed.assert_opened_one_step_wide(OPTIONS);
    let layout = bed.layout();
    let window = layout.floating.iter().find(|window| window.contains(&OPTIONS)).expect("the toolbar floats");
    assert_eq!(window.column.steps, Some(1));
    assert!((window.rect.width() - grid().width(1)).abs() <= 1.0, "the window ({:?}) is one step wide", window.rect);
}

/// Specs in which the plain panel's key names a toolbar.
#[derive(PlainData)]
struct ToolbarSpecs;

impl PanelSpecs<usize> for ToolbarSpecs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        if *panel == PLAIN { PanelSpec::new("Other toolbar").grid(grid()) } else { PanelSpec::new("Other canvas").canvas() }
    }
}

/// A plain panel dragged by its icon does not take the size of a toolbar that has the same key in another dock area.
#[trial]
fn an_icon_drag_takes_no_size_from_another_dock_area() {
    let halves = [Rect::from_min_size(Pos2::ZERO, Vec2::new(450.0, 700.0)), Rect::from_min_size(Pos2::new(450.0, 0.0), Vec2::new(450.0, 700.0))];
    let groups = vec![Group::new(vec![OPTIONS], 0), Group::new(vec![PLAIN], 0)];
    let mut first = Arc::new(Workspace::new(Layout::new(Some(beside(Column::new(groups).with_iconic(true))), Vec::new())));
    let mut second = Arc::new(Workspace::new(Layout::new(Some(over(vec![PLAIN])), Vec::new())));
    let (specs, others) = (Tracked::new(Specs::default()), Tracked::new(ToolbarSpecs));
    let mut fixture = Fixture::new(move |ui| {
        let mut panels = Panels { view: Rc::new(Cell::new(Rect::NOTHING)), ids: Rc::default() };
        ui.scope_builder(UiBuilder::new().max_rect(halves[0]), |ui| {
            DockArea::new("First dock", Bind::bound(&mut first), &specs, &mut panels, DockConfig::default()).show(ui);
        });
        ui.scope_builder(UiBuilder::new().max_rect(halves[1]), |ui| {
            DockArea::new("Second dock", Bind::bound(&mut second), &others, &mut panels, DockConfig::default()).show(ui);
        });
    });
    fixture.room(ROOM).settle();
    let icon = fixture.by_label("Plain").expect("the plain panel's icon").rect.center();
    fixture.drag_hold_at(icon, Vec2::new(-150.0, 200.0));
    let held = drag::active::<GroupDrag<usize>>(fixture.ctx()).expect("the icon is dragged");
    assert_eq!((&held.unit, held.fitted), (&DragUnit::Panel(PLAIN), None));
}

/// The toolbar is measured for its window as its drag starts; the panels after it keep the ids they had.
#[trial]
fn a_toolbar_drag_keeps_the_ids_of_what_follows() {
    let top = Node::split(Axis::Y, SplitSize::FixedFirst(120.0), Node::tabs(vec![RAIL], 0), Node::tabs(vec![CANVAS], 0));
    let root = Node::split(Axis::Y, SplitSize::FixedSecond(160.0), top, Node::tabs(vec![PLAIN], 0));
    let mut bed = bed(Layout::new(Some(root), Vec::new()));
    let before = bed.ids.borrow_mut().drain().collect::<HashSet<_>>();
    assert!(!before.is_empty(), "the plain panel shows");
    let from = bed.source(&SourceKind::GroupBar(RAIL));
    bed.fixture.drag_hold_at(from, Vec2::new(200.0, 150.0));
    let during = bed.ids.borrow().clone();
    assert!(!during.is_empty(), "the plain panel shows during the drag");
    assert!(during.is_subset(&before), "the plain panel's ids stay: {before:?}, then {during:?}");
    bed.fixture.release_at(from + Vec2::new(200.0, 150.0)).settle();
    bed.assert_fits(1);
}

/// A toolbar's window keeps the steps the user gave it when it moves, and one the app opened without steps stays
/// without them.
#[trial]
fn a_moved_toolbar_window_keeps_what_it_had() {
    for steps in [Some(3), None] {
        let mut bed = bed(Layout::new(Some(Node::tabs(vec![CANVAS], 0)), vec![floating_rail(steps)]));
        let before = bed.window();
        bed.drop_rail(Pos2::new(600.0, 300.0));
        assert_ne!(bed.window().min, before.min, "{steps:?}: the window moves");
        assert_eq!(bed.column().steps, steps, "{steps:?}: its steps stay");
    }
}
