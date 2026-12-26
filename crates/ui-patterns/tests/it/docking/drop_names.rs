//! The name of a dragged panel over a column of icons: on a chip beside adjoining columns, off every icon in them.

use craft_behavior::Axis;
use craft_behavior::dock::{Column, DockEdge, Floating, Group, Layout, Node, SplitSize, Workspace};
use craft_theme::{Contrast, Mode};
use craft_ui::contract::{Bind, BodyCx, PlainData, Role, Tracked};
use craft_ui::docking::{DockConfig, DockGrid, DockPanels, DockSizes, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::drag::{self, DropMark};
use craft_ui::runtime::env::{Direction, Scale};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, trial};
use egui::{Modifiers, Pos2, Rect, Shape, Ui, Vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const ROOM: Vec2 = Vec2::new(900.0, 500.0);

/// The panel of the tool rail.
const TOOLS: u32 = 9;

/// The panel with a content grid.
const CONTENT: u32 = 10;

/// The panels by name: their icons are the first letters.
#[derive(PlainData)]
struct Named;

impl PanelSpecs<u32> for Named {
    fn spec(&self, panel: &u32) -> PanelSpec {
        let spec = PanelSpec::new(match *panel {
            2 => "Color",
            3 => "Gradient",
            4 => "Stroke",
            5 => "Layers",
            TOOLS => "Tools",
            CONTENT => "Content",
            _ => "Canvas",
        });
        match *panel {
            TOOLS => spec.grid(grid()),
            CONTENT => spec.grid(DockGrid::new(40.0, 32.0, 6)),
            _ => spec,
        }
    }
}

/// The grid the tool rail lays its tools in.
fn grid() -> DockGrid {
    DockGrid::rail(6)
}

impl DockPanels<u32> for Named {
    fn body(&mut self, _: &u32, _: &mut Ui, _: &mut BodyCx<'_>) {}
}

/// The canvas beside a dock on `edge` of `columns`, `share` of the room wide, laid out in `direction`.
fn dock(edge: DockEdge, columns: Vec<Column<u32>>, share: f32, direction: Direction) -> Fixture {
    let (canvas, dock) = (Node::tabs(vec![1], 0), Node::dock(edge, columns));
    let root = match edge {
        DockEdge::Start => Node::split(Axis::X, SplitSize::Ratio(share), dock, canvas),
        _ => Node::split(Axis::X, SplitSize::Ratio(1.0 - share), canvas, dock),
    };
    let workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let specs = Tracked::new(Named);
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::given(Arc::clone(&workspace)), &specs, &mut Named, DockConfig::default()).show(ui);
    });
    fixture.direction(direction).room(ROOM).settle();
    fixture
}

/// A column collapsed to the icons of Color, Gradient and Stroke, each in a group of its own, `width` wide.
fn icons(width: Option<f32>) -> Column<u32> {
    let mut column = Column::new((2..=4).map(|panel| Group::new(vec![panel], 0)).collect()).with_iconic(true);
    column.iconic_width = width;
    column
}

/// The rect of the control with `role` named `name`.
fn control(fixture: &Fixture, role: Role, name: &str) -> Rect {
    let tree = fixture.tree();
    let found = fixture.by_role(role).into_iter().find(|node| craft_ui::testing::access::name(tree, node.node) == Some(name));
    found.unwrap_or_else(|| panic!("{name} shows")).rect
}

fn drag_to(fixture: &mut Fixture, from: Pos2, to: Pos2) {
    fixture.frame(vec![moved(from)]).frame(vec![press(from)]);
    for step in 1..=4 {
        fixture.frame(vec![moved(from + (to - from) * (step as f32 / 4.0))]);
    }
    fixture.frame(vec![moved(to)]);
}

/// The opaque chip under the last text `name` painted, which the ghost layer shows over everything; `None` where the
/// text lies on no chip. The panel's icon, its first letter, must stand on the chip too.
fn chip_of(fixture: &mut Fixture, name: &str) -> Option<Rect> {
    let shapes = fixture.frame_shapes();
    let at = shapes.iter().rposition(|shape| matches!(shape, Shape::Text(text) if text.galley.text() == name))?;
    let text = shapes[at].visual_bounding_rect();
    let fills = shapes[..at].iter().rev().filter_map(|shape| match shape {
        Shape::Rect(rect) if rect.fill.is_opaque() => Some(rect.rect),
        _ => None,
    });
    let chip = fills.into_iter().next().filter(|fill| fill.contains_rect(text))?;
    let letter = name.get(..1)?;
    let icon = shapes
        .iter()
        .any(|shape| matches!(shape, Shape::Text(text) if text.galley.text() == letter) && chip.contains_rect(shape.visual_bounding_rect()));
    assert!(icon, "the panel's icon stands before {name} on the chip {chip:?}");
    Some(chip)
}

/// A panel's icon dragged back over the column shows its icon and name on a chip off every button, on either side of the
/// window, in either direction and in a narrow and a labeled column. Over a button the mark is the group it joins;
/// between two it is a line.
#[trial]
fn an_icon_dragged_back_over_its_column_shows_its_name_beside_the_buttons() {
    for edge in [DockEdge::Start, DockEdge::End] {
        for direction in [Direction::Ltr, Direction::Rtl] {
            for width in [None, Some(160.0)] {
                let case = format!("{edge:?} {direction:?} {width:?}");
                let mut fixture = dock(edge, vec![icons(width)], 0.3, direction);
                let [color, gradient, stroke] = ["Color", "Gradient", "Stroke"].map(|name| control(&fixture, Role::BUTTON, name));

                drag_to(&mut fixture, color.center(), stroke.center());
                let mark = drag::mark(fixture.ctx()).unwrap_or_else(|| panic!("{case}: the column takes the panel"));
                let DropMark::Region { area, .. } = mark else { panic!("{case}: a drop on a button joins its group: {mark:?}") };
                assert!(area.contains(stroke.center()) && !area.contains(gradient.center()), "{case}: the mark {area:?} is the one group");
                let chip = chip_of(&mut fixture, "Color").unwrap_or_else(|| panic!("{case}: the name shows on a chip"));
                assert!([color, gradient, stroke, area].iter().all(|shown| !chip.intersects(*shown)), "{case}: the chip {chip:?} covers a button");

                let between = Pos2::new(stroke.center().x, (gradient.bottom() + stroke.top()) / 2.0);
                fixture.frame(vec![moved(between)]).frame(vec![moved(between)]);
                let mark = drag::mark(fixture.ctx());
                assert!(matches!(mark, Some(DropMark::Line { .. })), "{case}: a drop between two buttons makes a group there: {mark:?}");
                let chip = chip_of(&mut fixture, "Color").unwrap_or_else(|| panic!("{case}: the name shows between two buttons"));
                assert!([color, gradient, stroke].iter().all(|shown| !chip.intersects(*shown)), "{case}: the chip {chip:?} covers a button");
            }
        }
    }
}

/// The column nearer the window edge has another collapsed column on its roomier side; the chip stays off both.
#[trial]
fn an_icon_dragged_over_an_adjoining_column_shows_its_name_off_both_columns() {
    for edge in [DockEdge::Start, DockEdge::End] {
        let color = Column::new(vec![Group::new(vec![2], 0)]).with_iconic(true);
        let others = Column::new(vec![Group::new(vec![3], 0), Group::new(vec![4], 0)]).with_iconic(true);
        let mut fixture = dock(edge, vec![color, others], 0.3, Direction::Ltr);
        let [color, gradient, stroke] = ["Color", "Gradient", "Stroke"].map(|name| control(&fixture, Role::BUTTON, name));
        let (from, to, name) = if (color.center().x < gradient.center().x) == (edge == DockEdge::Start) {
            (gradient, color, "Gradient")
        } else {
            (color, gradient, "Color")
        };

        drag_to(&mut fixture, from.center(), to.center());
        let chip = chip_of(&mut fixture, name).expect("the name shows beside both columns");
        assert!(
            [color, gradient, stroke].iter().all(|button| !chip.intersects(*button)),
            "{edge:?}: the chip {chip:?} covers a button in the adjoining columns"
        );
    }
}

/// An icon dragged just past another column's canvas edge is still in that edge's drop band: its icon and name stay
/// beside the column, off the buttons and the pointer.
#[trial]
fn an_icon_dragged_past_a_columns_edge_keeps_its_name_beside_the_buttons() {
    for edge in [DockEdge::Start, DockEdge::End] {
        let source = Column::new(vec![Group::new(vec![2], 0), Group::new(vec![4], 0)]).with_iconic(true);
        let target = Column::new(vec![Group::new(vec![3], 0)]).with_iconic(true);
        let expanded = Column::new(vec![Group::new(vec![5], 0)]).with_width(200.0);
        let mut fixture = dock(edge, vec![source, target, expanded], 0.6, Direction::Ltr);
        let color = control(&fixture, Role::BUTTON, "Color");
        let gradient = control(&fixture, Role::BUTTON, "Gradient");
        let band = DockSizes::of(fixture.ctx()).column_edge_band;
        let x = if edge == DockEdge::Start { gradient.right() + band / 4.0 } else { gradient.left() - band / 4.0 };
        let to = Pos2::new(x, ROOM.y / 2.0);
        let buttons = [color, gradient, control(&fixture, Role::BUTTON, "Stroke")];

        drag_to(&mut fixture, color.center(), to);
        assert!(drag::mark(fixture.ctx()).is_some(), "{edge:?}: the edge takes the panel");
        let chip = chip_of(&mut fixture, "Color").expect("the icon and name still show past the column's edge");
        assert!(buttons.iter().all(|button| !chip.intersects(*button)), "{edge:?}: the chip {chip:?} covers a button");
        assert!(!chip.contains(to), "{edge:?}: the chip {chip:?} covers the pointer at {to:?}");
    }
}

/// The chip keeps off the buttons and lies in the window at another scale and theme.
#[trial]
fn the_name_stays_off_the_buttons_in_the_dark_theme_at_another_scale() {
    for scale in [1.25, 2.0] {
        let mut fixture = dock(DockEdge::End, vec![icons(None)], 0.3, Direction::Ltr);
        fixture.theme(Mode::Dark, Contrast::Standard).scale(Scale::new(scale)).settle();
        let (color, gradient) = (control(&fixture, Role::BUTTON, "Color"), control(&fixture, Role::BUTTON, "Gradient"));
        drag_to(&mut fixture, color.center(), gradient.center());
        let chip = chip_of(&mut fixture, "Color").expect("the name shows on a chip");
        assert!(!chip.intersects(gradient) && !chip.intersects(color), "{scale}: the chip {chip:?} covers a button");
        assert!(Rect::from_min_size(Pos2::ZERO, ROOM).contains_rect(chip), "{scale}: the chip {chip:?} leaves the window");
    }
}

/// A tab dragged out of an expanded column shows the panel's icon and name the same way over a collapsed column, and
/// over a tool rail.
#[trial]
fn a_tab_dragged_over_icons_or_a_tool_rail_shows_its_name_beside_them() {
    let expanded = || Column::new(vec![Group::new(vec![2], 0)]).with_width(200.0);
    let mut fixture = dock(DockEdge::Start, vec![Column::new(vec![Group::new(vec![3], 0)]).with_iconic(true), expanded()], 0.4, Direction::Ltr);
    let icon = control(&fixture, Role::BUTTON, "Gradient");
    let tab = control(&fixture, Role::TAB, "Color");
    drag_to(&mut fixture, tab.center(), icon.center());
    let chip = chip_of(&mut fixture, "Color").expect("the name shows beside the icons");
    assert!(!chip.intersects(icon), "the chip {chip:?} covers the icon {icon:?}");

    let rail = Column::new(vec![Group::new(vec![TOOLS], 0)]).with_steps(2);
    let mut fixture = dock(DockEdge::Start, vec![rail, expanded()], 0.4, Direction::Ltr);
    let tools = grid().resolved(&DockSizes::of(fixture.ctx())).width(2);
    let tab = control(&fixture, Role::TAB, "Color");
    // In the middle of the rail's two steps, at the window edge.
    let over = Pos2::new(tools / 2.0, ROOM.y / 2.0);
    drag_to(&mut fixture, tab.center(), over);
    let chip = chip_of(&mut fixture, "Color").expect("the name shows beside the rail");
    assert!(chip.left() > tools, "the chip {chip:?} covers the rail's tools, {tools} wide");
}

/// A rail whose spec already resolved its widths still keeps the dragged panel's name off its tools.
#[trial]
fn a_tab_dragged_over_a_resolved_tool_rail_keeps_its_name_beside_the_tools() {
    #[derive(PlainData)]
    struct ResolvedRail {
        #[plain_data(assume = "DockGrid contains only owned scalar values.")]
        grid: DockGrid,
    }

    impl PanelSpecs<u32> for ResolvedRail {
        fn spec(&self, panel: &u32) -> PanelSpec {
            let spec = Named.spec(panel);
            if *panel == TOOLS { spec.grid(self.grid) } else { spec }
        }
    }

    let rail = Column::new(vec![Group::new(vec![TOOLS], 0)]).with_steps(2);
    let expanded = Column::new(vec![Group::new(vec![2], 0)]).with_width(200.0);
    let root = Node::split(Axis::X, SplitSize::Ratio(0.4), Node::dock(DockEdge::Start, vec![rail, expanded]), Node::tabs(vec![1], 0));
    let workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let specs = std::cell::OnceCell::new();
    let mut fixture = Fixture::new(move |ui| {
        let specs = specs.get_or_init(|| Tracked::new(ResolvedRail { grid: DockGrid::rail(6).resolved(&DockSizes::of(ui.ctx())) }));
        DockArea::new("Dock", Bind::given(Arc::clone(&workspace)), specs, &mut Named, DockConfig::default()).show(ui);
    });
    fixture.room(ROOM).settle();
    let tools = grid().resolved(&DockSizes::of(fixture.ctx())).width(2);
    let tab = control(&fixture, Role::TAB, "Color");
    drag_to(&mut fixture, tab.center(), Pos2::new(tools / 2.0, ROOM.y / 2.0));
    let chip = chip_of(&mut fixture, "Color").expect("the name shows beside the resolved rail");
    assert!(chip.left() > tools, "the chip {chip:?} covers the resolved rail's tools, {tools} wide");
}

/// A content grid takes stepped widths without keeping a drag's name outside its region mark.
#[trial]
fn a_tab_dragged_over_a_content_grid_shows_its_name_inside_the_region() {
    let content = Column::new(vec![Group::new(vec![CONTENT], 0)]).with_steps(2);
    let expanded = Column::new(vec![Group::new(vec![2], 0)]).with_width(200.0);
    let mut fixture = dock(DockEdge::Start, vec![content, expanded], 0.4, Direction::Ltr);
    let tab = control(&fixture, Role::TAB, "Color");
    let width = Named.spec(&CONTENT).grid.expect("the panel declares a content grid").width(2);
    drag_to(&mut fixture, tab.center(), Pos2::new(width / 2.0, ROOM.y / 2.0));
    let mark = drag::mark(fixture.ctx());
    let Some(DropMark::Region { area, .. }) = mark else { panic!("the content grid marks the joined region: {mark:?}") };
    let shapes = fixture.frame_shapes();
    let name = shapes.iter().rfind(|shape| matches!(shape, Shape::Text(text) if text.galley.text() == "Color"));
    let name = name.expect("the drag's name shows").visual_bounding_rect();
    assert!(area.contains_rect(name), "the name {name:?} lies inside the content grid's region {area:?}");
}

/// An inactive rail tab keeps a drag's name inside the active content grid's region mark.
#[trial]
fn a_tab_dragged_over_a_content_grid_with_an_inactive_rail_shows_its_name_inside_the_region() {
    let content = Column::new(vec![Group::new(vec![CONTENT, TOOLS], 0)]).with_steps(2);
    let expanded = Column::new(vec![Group::new(vec![2], 0)]).with_width(200.0);
    let mut fixture = dock(DockEdge::Start, vec![content, expanded], 0.4, Direction::Ltr);
    let tab = control(&fixture, Role::TAB, "Color");
    let width = Named.spec(&CONTENT).grid.expect("the panel declares a content grid").width(2);
    drag_to(&mut fixture, tab.center(), Pos2::new(width / 2.0, ROOM.y / 2.0));
    let mark = drag::mark(fixture.ctx());
    let Some(DropMark::Region { area, .. }) = mark else { panic!("the content grid marks the joined region: {mark:?}") };
    let shapes = fixture.frame_shapes();
    let name = shapes.iter().rfind(|shape| matches!(shape, Shape::Text(text) if text.galley.text() == "Color"));
    let name = name.expect("the drag's name shows").visual_bounding_rect();
    assert!(area.contains_rect(name), "the name {name:?} lies inside the content grid's region {area:?}");
}

/// A rail grid without columns sizes as content and keeps the drag's name inside its region mark.
#[trial]
fn a_tab_dragged_over_an_invalid_rail_grid_shows_its_name_inside_the_region() {
    #[derive(PlainData)]
    struct InvalidRail;

    impl PanelSpecs<u32> for InvalidRail {
        fn spec(&self, panel: &u32) -> PanelSpec {
            let spec = Named.spec(panel);
            if *panel == TOOLS {
                let mut grid = DockGrid::rail(6);
                grid.most = 0;
                spec.grid(grid)
            } else {
                spec
            }
        }
    }

    let rail = Column::new(vec![Group::new(vec![TOOLS], 0)]).with_steps(2);
    let expanded = Column::new(vec![Group::new(vec![2], 0)]).with_width(200.0);
    let root = Node::split(Axis::X, SplitSize::Ratio(0.4), Node::dock(DockEdge::Start, vec![rail, expanded]), Node::tabs(vec![1], 0));
    let workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let specs = Tracked::new(InvalidRail);
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::given(Arc::clone(&workspace)), &specs, &mut Named, DockConfig::default()).show(ui);
    });
    fixture.room(ROOM).settle();
    let tab = control(&fixture, Role::TAB, "Color");
    let tools = control(&fixture, Role::TAB, "Tools");
    drag_to(&mut fixture, tab.center(), Pos2::new(tools.center().x, ROOM.y / 2.0));
    let mark = drag::mark(fixture.ctx());
    let Some(DropMark::Region { area, .. }) = mark else { panic!("the invalid rail grid marks the joined region: {mark:?}") };
    let shapes = fixture.frame_shapes();
    let name = shapes.iter().rfind(|shape| matches!(shape, Shape::Text(text) if text.galley.text() == "Color"));
    let name = name.expect("the drag's name shows").visual_bounding_rect();
    assert!(area.contains_rect(name), "the name {name:?} lies inside the invalid rail grid's region {area:?}");
}

/// A tool rail below a content grid keeps a dragged tab's name off their stepped column.
#[trial]
fn a_tab_dragged_over_a_tool_rail_below_a_content_grid_shows_its_name_off_the_column() {
    let column = Column::new(vec![Group::new(vec![CONTENT], 0), Group::new(vec![TOOLS], 0)]).with_steps(2);
    let expanded = Column::new(vec![Group::new(vec![2], 0)]).with_width(200.0);
    let mut fixture = dock(DockEdge::Start, vec![column, expanded], 0.4, Direction::Ltr);
    let tab = control(&fixture, Role::TAB, "Color");
    // The column takes the content grid's width; the rail's group is the lower one.
    let width = Named.spec(&CONTENT).grid.expect("the panel declares a content grid").width(2);
    let over = Pos2::new(width / 2.0, ROOM.y * 0.75);
    drag_to(&mut fixture, tab.center(), over);
    let mark = drag::mark(fixture.ctx());
    let Some(DropMark::Region { area, .. }) = mark else { panic!("the tool rail marks the joined region: {mark:?}") };
    assert!(area.contains(over) && area.top() > 0.0, "the mark {area:?} joins the lower group under the pointer");
    let chip = chip_of(&mut fixture, "Color").expect("the name shows beside the mixed column");
    assert!(chip.left() > width, "the chip {chip:?} covers the column, {width} wide");
}

/// The icons of a whole column dragged out over the canvas mark the strip they land as, with the name beside it.
#[trial]
fn a_strip_dragged_out_over_the_canvas_shows_its_name_beside_it() {
    let side = Column::new(vec![Group::new(vec![2], 0)]).with_iconic(true);
    let mut fixture = dock(DockEdge::End, vec![side], 0.3, Direction::Ltr);
    let icon = control(&fixture, Role::BUTTON, "Color");
    // Held with the key that floats a panel.
    let outside = Pos2::new(300.0, 250.0);
    drag_to(&mut fixture, icon.center(), outside);
    fixture.hold(Modifiers::COMMAND);
    fixture.frame(vec![moved(outside)]).frame(vec![moved(outside)]);
    let mark = drag::mark(fixture.ctx());
    let Some(DropMark::Region { area, .. }) = mark else { panic!("a float marks the strip it lands as: {mark:?}") };
    assert!(area.contains(outside), "the strip {area:?} lands under the pointer");
    let chip = chip_of(&mut fixture, "Color").expect("the name shows beside the strip");
    assert!(!chip.intersects(area), "the chip {chip:?} covers the strip {area:?}");
}

/// The icon of a floating window collapsed to its one panel, dragged to another place, marks the strip where it lands,
/// under the pointer, with the name beside it; the window keeps its expanded size.
#[trial]
fn a_collapsed_window_dragged_by_its_icon_lands_its_strip_under_the_pointer() {
    let column = Column::new(vec![Group::new(vec![2], 0)]).with_iconic(true);
    let window = Floating::new(100, column, Rect::from_min_size(Pos2::new(100.0, 60.0), Vec2::new(260.0, 300.0)));
    let expanded = window.rect.size();
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![1], 0)), vec![window])))));
    let (held, specs) = (Rc::clone(&workspace), Tracked::new(Named));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = Arc::clone(&held.borrow());
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut Named, DockConfig::default()).show(ui);
        *held.borrow_mut() = workspace;
    });
    fixture.room(ROOM).settle();
    let icon = control(&fixture, Role::BUTTON, "Color");
    let to = Pos2::new(700.0, 200.0);
    drag_to(&mut fixture, icon.center(), to);
    fixture.hold(Modifiers::COMMAND);
    fixture.frame(vec![moved(to)]).frame(vec![moved(to)]);
    let mark = drag::mark(fixture.ctx());
    let Some(DropMark::Region { area, .. }) = mark else { panic!("the move marks the strip: {mark:?}") };
    assert!(area.contains(to) && area.width() < expanded.x, "the mark {area:?} is the strip under the pointer, not the window");
    let chip = chip_of(&mut fixture, "Color").expect("the name shows beside the strip");
    assert!(!chip.intersects(area), "the chip {chip:?} covers the strip {area:?}");

    fixture.frame_held(vec![release(to)]);
    fixture.hold(Modifiers::NONE);
    fixture.settle();
    let icon = control(&fixture, Role::BUTTON, "Color");
    assert!(area.contains_rect(icon), "the icon {icon:?} landed in the marked strip {area:?}");
    let rect = workspace.borrow().layout().floating.iter().find(|window| window.contains(&2)).map(|window| window.rect);
    assert_eq!(rect.map(|rect| rect.size()), Some(expanded), "the window keeps its expanded size");
}
