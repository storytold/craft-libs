//! An iconic column's flyout lays a panel's body out as the same column does docked: the body is measured at the
//! flyout's width, as wide as it then shows, and a collection that fills takes the height its rows need, up to the
//! dock's.

use craft_behavior::dock::{Column, DockEdge, Group, Layout, Node, Workspace};
use craft_behavior::keyed;
use craft_ui::contract::{Bind, BodyCx, PlainData, Props as _, Scroll, Show as _, ShowCollection as _, ShowContainer as _, Sizing, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, PanelSpec, PanelSpecs};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::ThumbAspect;
use craft_ui::patterns::dock::DockArea;
use craft_ui::testing::layout::Block;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, Frames, trial};
use craft_ui::tile_grid::{Tile, TileGrid};
use craft_ui_test_kit::contract::{Panel, Seen};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const PANEL: usize = 21;
const ROOM: Vec2 = Vec2::new(1200.0, 600.0);
/// The column's width.
const WIDTH: f32 = 480.0;

#[derive(PlainData)]
struct Named;

impl PanelSpecs<usize> for Named {
    fn spec(&self, panel: &usize) -> PanelSpec {
        PanelSpec::new(format!("Panel {panel}"))
    }
}

/// What the panel's body holds.
#[derive(Clone, Copy, Debug)]
enum Content {
    /// A scrolling form with a row: a panel that fills the width, beside a block 100 points wide.
    Row,
    /// A grid of this many tiles, which fills the panel.
    Tiles(usize),
    /// Two such grids in a stack that fills the panel.
    TwoGrids(usize),
}

/// The body records the rectangles of its filling content.
struct Body {
    content: Content,
    took: Rc<Cell<[Rect; 2]>>,
}

impl DockPanels<usize> for Body {
    fn body(&mut self, _: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        match self.content {
            Content::Row => {
                let seen = RefCell::new(Seen::default());
                Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
                    Row::new().show(ui, |ui, _| {
                        Panel::new().sizing(Sizing::FillWidth).seen(&seen).id_salt("filling").show(ui, |ui, _| {
                            Block::new(Vec2::new(10.0, 10.0)).show(ui);
                        });
                        Block::new(Vec2::new(100.0, 20.0)).show(ui);
                    });
                });
                self.took.set([seen.borrow().rect, Rect::NOTHING]);
            }
            Content::Tiles(count) => self.took.set([grid(count, "first", ui), Rect::NOTHING]),
            Content::TwoGrids(count) => {
                Stack::new().fill().show(ui, |ui, _| {
                    self.took.set([grid(count, "first", ui), grid(count, "second", ui)]);
                });
            }
        }
    }
}

/// A grid of `count` tiles that fills its body, and the rect it took.
fn grid(count: usize, id_salt: &'static str, ui: &mut Ui) -> Rect {
    let tiles: Vec<usize> = (0..count).collect();
    let shown = TileGrid::<usize>::new("Tiles")
        .id_salt(id_salt)
        .show_items(ui, &keyed(&tiles, |tile| *tile), &mut |key, _| Tile::new(format!("{key}")).thumb(ThumbAspect::SQUARE, |_, _| ()));
    shown.response.response.rect
}

/// Measure the content in a docked column or its flyout. Both use [`WIDTH`].
fn took(content: Content, iconic: bool) -> [Rect; 2] {
    let took = Rc::new(Cell::new([Rect::NOTHING; 2]));
    let mut column = Column::new(vec![Group::new(vec![PANEL], 0)]).with_width(WIDTH);
    column.iconic = iconic;
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(Node::dock(DockEdge::End, vec![column])), Vec::new())));
    let specs = Tracked::new(Named);
    let mut panels = Body { content, took: Rc::clone(&took) };
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, DockConfig::default()).show(ui);
    });
    fixture.room(ROOM).settle();
    if iconic {
        let icon = fixture.by_label(&format!("Panel {PANEL}")).expect("the iconic column's icon").rect.center();
        fixture.click_at(icon).settle();
        fixture.frame(vec![moved(Pos2::new(10.0, 590.0))]).settle();
    }
    took.get()
}

#[trial]
fn a_row_in_a_flyout_shares_the_width_as_the_docked_one() {
    let ([docked, _], [flyout, _]) = (took(Content::Row, false), took(Content::Row, true));
    assert!(docked.width() > 200.0 && docked.width() < WIDTH - 100.0, "docked, the panel leaves the block beside it its room: {docked:?}");
    assert_eq!(flyout.size(), docked.size(), "the panel leaves the block its room in the flyout too");
}

/// A grid whose rows are together taller than any component may be (`MAX_EXTENT`).
#[trial]
fn a_flyout_shows_a_grid_of_any_length_up_to_the_docks_height() {
    let [single, _] = took(Content::Tiles(20_000), true);
    assert!(single.height() > 0.75 * ROOM.y, "the grid fills most of the dock's height: {single:?}");
    assert!(single.bottom() <= ROOM.y, "the grid ends inside the dock: {single:?}");

    let [first, second] = took(Content::TwoGrids(20_000), true);
    let (first_height, second_height) = (first.height(), second.height());
    assert!(first_height > 0.0 && second_height > 0.0, "both grids have positive height: {first:?}, {second:?}");
    assert!(first_height.min(second_height) >= 0.8 * first_height.max(second_height), "the grids share the height: {first:?}, {second:?}");
    assert!(second.top() >= first.bottom(), "the second grid starts below or at the bottom of the first: {first:?}, {second:?}");
    assert!(first_height + second_height > 0.75 * ROOM.y, "the grids fill most of the dock's height: {first:?}, {second:?}");
    assert!(first.bottom() <= ROOM.y && second.bottom() <= ROOM.y, "both grids end inside the dock: {first:?}, {second:?}");
}

/// The fallback height keeps ordinary content, explicit row limits and minimum rows intact.
#[trial]
fn unbounded_scrolling_grids_preserve_content_and_row_limits() {
    let measured = |count: usize, min, max, natural| {
        let mut frames = Frames::new();
        let height = Cell::new(0.0);
        frames.frame(vec![], |ui| {
            let mut panel = Panel::new().id_salt("measured grid");
            let size = panel.measure_in(ui, craft_behavior::Proposal::Width(WIDTH), |ui, _| {
                let tiles: Vec<usize> = (0..count).collect();
                let grid = TileGrid::<usize>::new("Tiles").min_rows(min).natural_height(natural);
                let grid = if let Some(max) = max { grid.max_rows(max) } else { grid };
                let _ = grid
                    .show_items(ui, &keyed(&tiles, |tile| *tile), &mut |key, _| Tile::new(format!("{key}")).thumb(ThumbAspect::SQUARE, |_, _| ()));
            });
            height.set(size.y);
        });
        height.get()
    };
    let short = measured(2, 0, None, false);
    assert!(short > 0.0);
    assert_eq!(short, measured(2, 0, None, true), "short scrolling grids keep their natural height");
    let long = measured(20_000, 0, None, false);
    assert!(long > short && long < craft_ui::contract::MAX_EXTENT, "long grids stay measurable: {long}");
    let capped = measured(20_000, 0, Some(2), false);
    assert!(capped > 0.0 && capped < long, "explicit row caps still bound the grid: {capped}");
    let minimum = measured(20_000, 80, None, false);
    assert!(minimum > long, "minimum rows can exceed the fallback height: {minimum}");
    assert_eq!(minimum, measured(20_000, 80, Some(80), false), "the fallback preserves the minimum rows");
    let natural = measured(200, 0, None, true);
    assert!(natural > long, "a grid that does not scroll keeps its taller content: {natural}");
}
