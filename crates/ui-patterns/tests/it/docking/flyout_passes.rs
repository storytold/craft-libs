//! An open flyout measures its group and then shows it in the same pass. A content-sized column in its body whose held
//! child sweeps again at the column's width keeps one pass per frame at rest: no frame runs a discarded pass.

use craft_behavior::dock::{Column, DockEdge, Group, Layout, Node, Workspace};
use craft_ui::contract::{Bind, BodyCx, PlainData, Props as _, Show as _, ShowContainer as _, Sizing, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::testing::layout::Block;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::{Panel, Seen};
use egui::{Pos2, Ui, Vec2};
use std::cell::{Cell, RefCell};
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

/// The flyout's body: with no sibling width, one fill-width panel that records the width the body gives it; with one,
/// a content-sized column of a fill-width panel holding a fill-width panel around a narrow block, over a block
/// `sibling` wide.
struct Body {
    sibling: Rc<Cell<Option<f32>>>,
    room: Rc<RefCell<Seen>>,
}

impl DockPanels<usize> for Body {
    fn body(&mut self, _: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        let Some(sibling) = self.sibling.get() else {
            Panel::new().sizing(Sizing::FillWidth).seen(&self.room).id_salt("room").show(ui, |ui, _| {
                Block::new(Vec2::new(10.0, 10.0)).show(ui);
            });
            return;
        };
        Panel::new().id_salt("column").show(ui, |ui, _| {
            Panel::new().sizing(Sizing::FillWidth).id_salt("held").show(ui, |ui, _| {
                Panel::new().sizing(Sizing::FillWidth).id_salt("inner").show(ui, |ui, _| {
                    Block::new(Vec2::new(60.0, 20.0)).show(ui);
                });
            });
            Block::new(Vec2::new(sibling, 20.0)).show(ui);
        });
    }
}

/// A dock whose iconic column's flyout is open on [`Body`], settled with the pointer away from it.
fn open_flyout(sibling: Rc<Cell<Option<f32>>>, room: Rc<RefCell<Seen>>) -> Fixture {
    let mut iconic = Column::new(vec![Group::new(vec![PANEL], 0)]).with_width(240.0);
    iconic.iconic = true;
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(Node::dock(DockEdge::End, vec![iconic])), Vec::new())));
    let specs = Tracked::new(Named);
    let mut panels = Body { sibling, room };
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, DockConfig::default()).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    let icon = fixture.by_label(&format!("Panel {PANEL}")).expect("the iconic column's icon").rect.center();
    fixture.click_at(icon).settle();
    fixture.frame(vec![moved(Pos2::new(10.0, 590.0))]).settle();
    fixture
}

/// The held child measures content-sized in the column's first sweep and across the column in its second, in rooms
/// less than a pixel apart when the column's other child is just narrower than the body. The flyout's measure keeps
/// that run's transcript, and its show runs the column again: the two sweeps' records are told apart, and every frame
/// at rest runs one pass.
#[trial]
fn a_column_just_narrower_than_a_flyout_body_runs_one_pass_a_frame() {
    let (sibling, room) = (Rc::new(Cell::new(None)), Rc::new(RefCell::new(Seen::default())));
    let width = {
        let _fixture = open_flyout(Rc::clone(&sibling), Rc::clone(&room));
        room.borrow().rect.width()
    };
    assert!(width > 60.0, "the flyout's body gives a fill-width child its width: {width}");
    sibling.set(Some(width - 0.25));
    let mut fixture = open_flyout(sibling, room);
    let passes: Vec<usize> = (0..10).map(|_| fixture.frame(Vec::new()).passes()).collect();
    assert_eq!(passes, vec![1; 10], "each frame at rest runs one pass");
}
