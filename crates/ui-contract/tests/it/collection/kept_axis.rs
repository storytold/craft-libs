//! A collection whose axis keeps its left-to-right order (`Props::ltr_axis`) under a right-to-left interface: its
//! rows, header, bodies and scroll bar stand in the order its parts are registered in.

use super::kit::{Count, Dismissed, ROW_H, Row, RowOut};
use super::table::Table;
use crate::body::kept_axis::sideways;
use craft_behavior::{CanvasTransform, ColumnKey, ColumnWidth, ItemSource, PartKey, Selection, SpanLayout};
use craft_ui::contract::{
    BodyCx, Collection, CollectionEvent, CollectionProps, CollectionResponse, ColumnEvent, ColumnSpec, Common, Component, ContainerProps, Cx,
    PaintUi, Props as _, Role, Scroll, Show as _, ShowCollection as _, ShowContainer as _, Sizing, THUMB, scroll_position,
};
use craft_ui::runtime::env::{Direction, Env};
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::{Block, in_region};
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Pos2, Rect, Ui, Vec2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const ORIGIN: Pos2 = Pos2::new(40.0, 40.0);
const VIEW: Vec2 = vec2(400.0, 240.0);
/// The interface's direction, whether the axis keeps its order, and whether the content runs left to right.
const CASES: [(Direction, bool, bool); 3] = [(Direction::Ltr, false, true), (Direction::Rtl, true, true), (Direction::Rtl, false, false)];
/// The vertical bar of a collection.
const BAR_Y: PartKey = PartKey::new("items_scroll");

fn view() -> Rect {
    Rect::from_min_size(ORIGIN, VIEW)
}

/// A fixture with room for the view, in `direction`.
fn fixture_in(direction: Direction, mut show: impl FnMut(&mut Ui) + 'static) -> Fixture {
    let mut fixture = Fixture::new(move |ui| in_region(ui, view(), &mut show));
    fixture.room(VIEW + ORIGIN.to_vec2() * 2.0).direction(direction).settle();
    fixture
}

/// The cells of a row stand in the order of the header cells over them, so a press over a column sorts that column, and
/// the header label starts at the start side of its cell.
#[trial]
fn a_header_press_sorts_the_column_shown_under_it() {
    for (direction, kept, left_to_right) in CASES {
        let cells: Rc<RefCell<Vec<(ColumnKey, Rect)>>> = Rc::default();
        let sorted: Rc<RefCell<Vec<ColumnKey>>> = Rc::default();
        let shown = (cells.clone(), sorted.clone());
        let mut fixture = fixture_in(direction, move |ui| {
            let columns = [("first", 100.0), ("second", 200.0)]
                .map(|(name, width)| ColumnSpec::new(ColumnKey::new(name), name, ColumnWidth::Fixed(width)).sortable())
                .to_vec();
            let table = Table::new(CollectionProps::new().columns(columns)).id_salt("table");
            let table = if kept { table.ltr_axis() } else { table };
            let out = table.show_items(ui, &Count(3), &mut |key, cx| {
                if *key == 0 {
                    *shown.0.borrow_mut() = cx.cells().to_vec();
                }
                Row::new()
            });
            shown.1.borrow_mut().extend(out.events.into_iter().filter_map(|event| match event {
                CollectionEvent::Column(ColumnEvent::Sort { key, .. }) => Some(key),
                _ => None,
            }));
        });
        let case = format!("{direction:?}, kept {kept}");
        let cell = |name: &'static str| cells.borrow().iter().find(|(key, _)| *key == ColumnKey::new(name)).expect("the column's cell").1;
        let (first, second) = (cell("first"), cell("second"));
        assert_eq!(first.right() <= second.left(), left_to_right, "{case}: the cells' order: {first:?} {second:?}");

        let label = fixture.texts().iter().find(|text| text.text == "first").expect("the header label is painted").rect;
        assert!(first.x_range().contains(label.center().x), "{case}: the label stands over its cells: {label:?} {first:?}");
        assert_eq!(label.left() - first.left() < first.right() - label.right(), left_to_right, "{case}: the label's side: {label:?} {first:?}");

        for (name, cell) in [("first", first), ("second", second)] {
            sorted.borrow_mut().clear();
            fixture.click_at(Pos2::new(cell.center().x, label.center().y));
            assert_eq!(*sorted.borrow(), [ColumnKey::new(name)], "{case}: a press over {name}");
        }
    }
}

/// The vertical scroll bar is painted where it is pressed, at the end side of the rows.
#[trial]
fn the_vertical_bar_is_painted_where_it_is_pressed() {
    for (direction, kept, left_to_right) in CASES {
        let id = Id::unique("rows");
        let mut fixture = fixture_in(direction, move |ui| {
            let table = Table::new(CollectionProps::new().docked_bar(true)).id(id);
            let table = if kept { table.ltr_axis() } else { table };
            table.show_items(ui, &Count(100), &mut |_, _| Row::new());
        });
        let case = format!("{direction:?}, kept {kept}");
        let thumb = fixture.part_rect(id, BAR_Y.at(THUMB)).expect("the vertical thumb is registered");
        assert_eq!(thumb.center().x > view().center().x, left_to_right, "{case}: the bar's side: {thumb:?}");
        let painted = fixture
            .frame_shapes()
            .iter()
            .map(egui::Shape::visual_bounding_rect)
            .any(|bounds| bounds.height() > thumb.height() / 2.0 && bounds.is_positive() && thumb.expand(1.0).contains_rect(bounds));
        assert!(painted, "{case}: the thumb is painted at {thumb:?}");
    }
}

/// A sideways wheel moves the content of a wide table the way the wheel turns: toward the table's end on the right when
/// the content runs left to right, on the left when it runs right to left. At the table's end the wheel goes on to the
/// page around it, and a wheel back moves the table to its start.
#[trial]
fn a_sideways_wheel_follows_the_direction_of_a_wide_table() {
    let table_view = Rect::from_min_size(ORIGIN + vec2(50.0, 40.0), vec2(250.0, 120.0));
    for (direction, kept, left_to_right) in CASES {
        let cells: Rc<RefCell<Vec<(ColumnKey, Rect)>>> = Rc::default();
        let shown = cells.clone();
        let page = Id::unique("page");
        let mut fixture = fixture_in(direction, move |ui| {
            let around = Slab::new(ContainerProps::new().scroll(Scroll::horizontal())).id(page);
            let around = if kept { around.ltr_axis() } else { around };
            around.show(ui, |ui, _| Block::new(vec2(1200.0, VIEW.y)).show(ui));
            in_region(ui, table_view, |ui| {
                let columns = ["first", "middle", "last"].map(|name| ColumnSpec::new(ColumnKey::new(name), name, ColumnWidth::Fixed(200.0))).to_vec();
                let table = Table::new(CollectionProps::new().columns(columns)).id_salt("table");
                let table = if kept { table.ltr_axis() } else { table };
                table.show_items(ui, &Count(2), &mut |key, cx| {
                    if *key == 0 {
                        *shown.borrow_mut() = cx.cells().to_vec();
                    }
                    Row::new()
                });
            });
        });
        let case = format!("{direction:?}, kept {kept}");
        let cell = |name: &'static str| cells.borrow().iter().find(|(key, _)| *key == ColumnKey::new(name)).expect("the column's cell").1;
        let in_view = |rect: Rect| table_view.x_range().contains(rect.center().x);
        let page_at = |fixture: &Fixture| scroll_position(fixture.ctx(), page).x;
        let forward = if left_to_right { -1.0 } else { 1.0 };
        let start = cell("first");
        assert!(in_view(start) && !in_view(cell("last")), "{case}: premise: the table starts at its first column");

        fixture.frame(vec![pointer::moved(table_view.center())]).frame(vec![sideways(forward * 60.0)]).settle();
        let moved = cell("first").center().x - start.center().x;
        assert!(moved * forward > 0.0, "{case}: the rows move with the wheel: {moved}");
        fixture.frame(vec![sideways(forward * 10_000.0)]).settle();
        assert!(in_view(cell("last")), "{case}: the wheel reaches the last column: {:?}", cell("last"));
        assert_eq!(page_at(&fixture), 0.0, "{case}: the page stays while the table takes the wheel");

        // The next gesture starts at the table's end.
        fixture.advance(1.0).frame(vec![sideways(forward * 60.0)]).settle();
        assert!(page_at(&fixture) > 0.0, "{case}: at its end the table hands the wheel to the page");
        fixture.advance(1.0).frame(vec![sideways(-forward * 10_000.0)]).settle();
        assert!((cell("first").center().x - start.center().x).abs() < 0.5, "{case}: the wheel back returns to the start: {:?}", cell("first"));
    }
}

/// The direction each named place of a `Board` ran in, once per run.
type Log = Rc<RefCell<Vec<(&'static str, Direction)>>>;

/// A leaf, and the item of a `Board`, that notes the direction it runs in under `name`.
#[derive(craft_ui::contract::Component)]
struct Noted {
    #[common]
    common: Common,
    name: &'static str,
    log: Log,
}

impl Noted {
    fn new(name: &'static str, log: &Log) -> Self {
        Noted { common: Common::new(), name, log: log.clone() }
    }
}

impl Component for Noted {
    const ROLE: Role = Role::LIST_ITEM;
    type Style = PlainStyle;
    type Output = RowOut;

    fn style(_: &StyleCx<'_>, _: NotedStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(10.0, 10.0))
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.log.borrow_mut().push((self.name, cx.env.direction()));
    }

    fn finish(self, cx: Cx<'_, Self>) -> RowOut {
        RowOut { response: cx.response.clone(), event: None }
    }
}

/// A collection as wide as its content, with rows as tall as they measure, that shows a component in every place a
/// collection has for one: its rows, over them, below them and in its empty state.
#[derive(craft_ui::contract::Component)]
#[component(collection)]
struct Board {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
    log: Log,
}

impl Component for Board {
    const ROLE: Role = Role::LIST;
    type Style = PlainStyle;
    type Output = CollectionResponse<usize, Dismissed>;

    fn style(_: &StyleCx<'_>, _: BoardStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for Board {
    type Key = usize;
    type ItemLayout = SpanLayout;
    type Selection = Selection<usize>;
    type Item<'r> = Noted;
    type ItemEvent = Dismissed;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn item_layout(&self, source: &dyn ItemSource<usize>, width: f32, _: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::sized(source, width, ROW_H)
    }

    fn paint_body_under(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        ui.child("under", Rect::from_min_size(cx.rect.min, Vec2::splat(10.0)), Noted::new("under the rows", &self.log));
    }

    fn paint_body_over(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        ui.child("over", Rect::from_min_size(cx.rect.min, Vec2::splat(10.0)), Noted::new("over the rows", &self.log));
    }

    fn has_tail_body(&self) -> bool {
        true
    }

    fn show_tail_body(&mut self, ui: &mut Ui) {
        Noted::new("below the rows", &self.log).id_salt("tail").show(ui);
    }

    fn empty(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        self.log.borrow_mut().push(("the empty state's context", cx.env.direction()));
        Noted::new("the empty state", &self.log).id_salt("empty").show(ui);
    }

    fn empty_height(&self, _: f32, ui: &Ui, cx: &StyleCx<'_>) -> f32 {
        let place = "the empty state's height";
        self.log.borrow_mut().extend([(place, cx.direction), (place, Env::of(ui).view().direction())]);
        ROW_H
    }

    fn empty_width(&self, ui: &Ui, cx: &StyleCx<'_>) -> f32 {
        let place = "the empty state's width";
        self.log.borrow_mut().extend([(place, cx.direction), (place, Env::of(ui).view().direction())]);
        ROW_H
    }
}

/// An empty collection that fills a room with no width, in a body that scrolls sideways, measures its empty state in the
/// direction it shows it in.
#[trial]
fn an_empty_collection_in_a_room_with_no_width_measures_in_its_direction() {
    for (direction, kept, left_to_right) in CASES {
        let log = Log::default();
        let shown = log.clone();
        let _fixture = fixture_in(direction, move |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::horizontal())).id_salt("sideways").show(ui, |ui, _| {
                let props = ContainerProps::new().sizing(Sizing::Fill);
                let board = Board { common: Common::new(), props, items: CollectionProps::new(), log: shown.clone() }.id_salt("board");
                let board = if kept { board.ltr_axis() } else { board };
                board.show_items(ui, &Count(0), &mut |_, _| Noted::new("a row", &shown));
            });
        });
        let inside = if left_to_right { Direction::Ltr } else { Direction::Rtl };
        let case = format!("{direction:?}, kept {kept}");
        let seen: Vec<Direction> =
            log.borrow().iter().filter(|(name, _)| *name == "the empty state's width").map(|(_, direction)| *direction).collect();
        assert!(!seen.is_empty(), "{case}: the empty state's width is measured");
        assert!(seen.iter().all(|direction| *direction == inside), "{case}: it is measured in {inside:?}: {seen:?}");
    }
}

/// Every component a collection shows or measures, and every context it hands to the host, has the direction the
/// collection lays out in; what the host shows after the collection has the interface's again.
#[trial]
fn everything_in_the_collection_runs_in_its_direction() {
    for ((direction, kept, left_to_right), zoomed) in CASES.into_iter().flat_map(|case| [(case, false), (case, true)]) {
        let (log, after): (Log, Log) = Default::default();
        let empty = Rc::new(Cell::new(false));
        let shown = (log.clone(), after.clone(), empty.clone());
        let mut fixture = fixture_in(direction, move |ui| {
            let count = if shown.2.get() { 0 } else { 3 };
            let props = ContainerProps::new().sizing(Sizing::Content);
            // A transformed body shows in a layer of its own.
            let props = if zoomed { props.transform(CanvasTransform::new(1.5, Vec2::ZERO)) } else { props };
            // The text gives the collection a width while it has no rows.
            let items = CollectionProps::new().empty("No rows");
            let board = Board { common: Common::new(), props, items, log: shown.0.clone() }.id_salt("board");
            let board = if kept { board.ltr_axis() } else { board };
            board.show_items(ui, &Count(count), &mut |_, cx| {
                shown.0.borrow_mut().push(("a row's context", cx.env.direction()));
                Noted::new("a row", &shown.0)
            });
            Noted::new("after the collection", &shown.1).id_salt("after").show(ui);
        });
        empty.set(true);
        fixture.settle();
        let inside = if left_to_right { Direction::Ltr } else { Direction::Rtl };
        let case = format!("{direction:?}, kept {kept}, zoomed {zoomed}");
        for place in [
            "a row's context",
            "a row",
            "under the rows",
            "over the rows",
            "below the rows",
            "the empty state's context",
            "the empty state",
            "the empty state's width",
            "the empty state's height",
        ] {
            let seen: Vec<Direction> = log.borrow().iter().filter(|(name, _)| *name == place).map(|(_, direction)| *direction).collect();
            assert!(!seen.is_empty(), "{case}: {place} ran");
            assert!(seen.iter().all(|direction| *direction == inside), "{case}: {place} runs in {inside:?}: {seen:?}");
        }
        let after = after.borrow();
        assert!(!after.is_empty() && after.iter().all(|(_, seen)| *seen == direction), "{case}: the interface's direction is back: {after:?}");
    }
}
