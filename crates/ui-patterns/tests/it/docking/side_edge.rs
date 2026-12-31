//! A panel alone in the innermost dock column, dragged by its tab to the edge that column stands at (photocraft#28295).

use craft_behavior::Axis;
use craft_behavior::dock::{Column, DockEdge, Group, Layout, Node, Permissions, SplitSize, Workspace};
use craft_ui::contract::{Bind, BodyCx, PlainData, Role, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const CANVAS: usize = 1;
const LAYERS: usize = 2;
const COLOR: usize = 3;

/// Panels named by number; every panel but the canvas takes a dock column at a side edge when `columns` is set.
#[derive(PlainData)]
struct Specs {
    columns: bool,
}

impl PanelSpecs<usize> for Specs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        PanelSpec::new(format!("Panel {panel}"))
    }

    fn permissions(&self, panel: &usize) -> Permissions {
        if *panel == CANVAS { Permissions::PROTECTED } else { Permissions::ALL.side_edge_columns(self.columns) }
    }
}

struct Panels(Rc<Cell<Rect>>);

impl DockPanels<usize> for Panels {
    fn body(&mut self, panel: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if *panel == CANVAS {
            self.0.set(ui.max_rect());
        }
    }
}

/// The layout before and after a drag of Layers' tab, alone in the column beside the canvas, to `by` points over the canvas
/// from that column's edge.
fn dragged(config: DockConfig, columns: bool, by: f32) -> (Layout<usize>, Layout<usize>) {
    let column = |panel: usize| Column::new(vec![Group::new(vec![panel], 0)]).with_width(200.0);
    let dock = Node::dock(DockEdge::End, vec![column(COLOR), column(LAYERS)]);
    let before = Layout::new(Some(Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![CANVAS], 0), dock)), Vec::new());
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(before.clone()))));
    let canvas = Rc::new(Cell::new(Rect::NOTHING));
    let (held, seen, specs) = (Rc::clone(&workspace), Rc::clone(&canvas), Tracked::new(Specs { columns }));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow().clone();
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut Panels(Rc::clone(&seen)), config.clone()).show(ui);
        *held.borrow_mut() = workspace;
    });
    fixture.room(Vec2::new(1000.0, 600.0)).settle();

    let name = format!("Panel {LAYERS}");
    let tab = fixture.by_role(Role::TAB).into_iter().find(|node| fixture.tree().name_of(node.node) == Some(&name)).expect("the tab shows");
    let (from, to) = (tab.rect.center(), Pos2::new(tab.rect.left() - by, canvas.get().center().y));
    fixture.frame(vec![moved(from)]).frame(vec![press(from)]);
    for step in 1..=4 {
        fixture.frame(vec![moved(from + (to - from) * (step as f32 / 4.0))]);
    }
    fixture.frame(vec![release(to)]).settle();
    let after = workspace.borrow().layout().clone();
    (before, after)
}

/// Released on the edge its column stands at, the panel stays in the column instead of floating: on the column's own band, and
/// without the new-dock zones also on the frame band of that side. Past the bands the same drag floats it, and without
/// [`Permissions::side_edge_columns`] the frame band takes it out of the dock.
#[trial]
fn a_lone_panel_released_on_its_own_columns_edge_stays_docked() {
    let framed = DockConfig::default().new_dock_zones(false);
    for (config, by) in [(DockConfig::default(), 8.0), (framed.clone(), 8.0), (framed.clone(), 16.0)] {
        let (before, after) = dragged(config.clone(), true, by);
        assert!(after.same_arrangement(&before), "{by}: {after:?}");
        let (_, floated) = dragged(config, true, 200.0);
        assert!(floated.floating.iter().any(|window| window.contains(&LAYERS)), "{floated:?}");
    }
    let (before, after) = dragged(framed, false, 16.0);
    assert!(!after.same_arrangement(&before) && after.floating.is_empty(), "{after:?}");
}
