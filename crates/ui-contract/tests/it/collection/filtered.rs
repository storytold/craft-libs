//! What the items of a collection's own view of its source (`Collection::filtered`) read.

use super::kit::{Dismissed, ROW_H, Row};
use craft_behavior::{DisplayOrder, ItemSource, Selection, SpanLayout, keyed};
use craft_ui::contract::{
    BindMut, Collection, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, Role, ShowCollection as _, Sizing,
};
use craft_ui::runtime::env::Env;
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};

/// The keys of the source.
const GIVEN: [usize; 3] = [10, 11, 12];

/// The key of a row the view adds.
const ADDED: usize = 99;

/// The keys the collection shows: a row of its own, then two of the source's in another order.
const SHOWN: [usize; 3] = [ADDED, 12, 10];

/// View rows with `ItemSource::given_at` at its default.
#[derive(Clone)]
struct Rows(Vec<usize>);

impl DisplayOrder<usize> for Rows {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        self.0[at]
    }
}

impl ItemSource<usize> for Rows {}

/// A collection that measures and shows the same view for any source.
#[derive(craft_ui::contract::Component)]
#[component(collection, unregistered)]
struct Reordered {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
    shown: Rows,
}

impl Reordered {
    fn new(shown: &[usize]) -> Self {
        Reordered {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::Fill),
            items: CollectionProps::new().rows_stamp(0),
            shown: Rows(shown.to_vec()),
        }
    }
}

impl Component for Reordered {
    const ROLE: Role = Role::LIST;
    type Style = PlainStyle;
    type Output = CollectionResponse<usize, Dismissed>;

    fn style(_: &StyleCx<'_>, _: ReorderedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for Reordered {
    type Key = usize;
    type ItemLayout = SpanLayout;
    type Selection = Selection<usize>;
    type Item<'r> = Row;
    type ItemEvent = Dismissed;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn selection(&mut self) -> Option<BindMut<'_, Selection<usize>>> {
        None
    }

    fn filtered<'s>(&self, _: &'s dyn ItemSource<usize>, _: &Env, _: Option<&usize>) -> Option<Box<dyn ItemSource<usize> + 's>> {
        Some(Box::new(self.shown.clone()))
    }

    fn measures_items(&self) -> bool {
        true
    }

    fn item_layout(&self, source: &dyn ItemSource<usize>, width: f32, _: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::new(source, width, ROW_H)
    }
}

/// Shows `source` in a `Reordered` list and records the key and caller position of each item built.
fn show(ui: &mut Ui, source: &dyn ItemSource<usize>, shown: &[usize], seen: &RefCell<Vec<(usize, usize)>>) {
    in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 200.0)), |ui| {
        Reordered::new(shown).show_items(ui, source, &mut |key, cx| {
            seen.borrow_mut().push((*key, cx.at));
            Row::new()
        });
    });
}

/// An item of a view without `given_at` still reads its position in the source the caller gave, when it is measured
/// and when it is shown: the first one of a key the source repeats. A row the source does not hold reads its position
/// in the view.
#[trial]
fn an_item_of_a_view_without_given_at_reads_its_position_in_the_source() {
    let seen = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    let repeated = [10_usize, 11, 12, 10];
    let source = keyed(&repeated, |key| *key);
    frames.idle(3, |ui| show(ui, &source, &SHOWN, &seen));
    let mut seen = seen.into_inner();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen, [(10, 0), (12, 2), (ADDED, 0)], "each key with the position its row reads");
}

/// Moving a row in the caller's source invalidates the kept measure when the view and its stamp stay the same.
#[trial]
fn a_change_of_the_source_measures_the_items_of_an_unchanged_view_again() {
    let seen = RefCell::new(Vec::new());
    let keys = Cell::new(GIVEN);
    let mut frames = Frames::new();
    let mut run = |ui: &mut Ui| {
        let keys = keys.get();
        let source = keyed(&keys, |key| *key);
        show(ui, &source, &SHOWN, &seen);
    };
    frames.idle(3, &mut run);
    seen.borrow_mut().clear();
    frames.idle(1, &mut run);
    let idle = seen.take().len();
    keys.set([11, 10, 12]);
    frames.idle(1, &mut run);
    let changed = seen.take();
    assert!(changed.contains(&(10, 1)), "the moved row reads its new position");
    assert!(changed.len() > idle, "the items are built to be measured, then shown: {} builds, {idle} in an idle frame", changed.len());
}

/// A source whose keys are their positions. Counts key reads and index lookups.
struct CountedSource {
    len: usize,
    indexed: bool,
    key_calls: Cell<usize>,
    index_calls: Cell<usize>,
}

impl DisplayOrder<usize> for CountedSource {
    fn len(&self) -> usize {
        self.len
    }

    fn key(&self, at: usize) -> usize {
        self.key_calls.set(self.key_calls.get() + 1);
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        self.index_calls.set(self.index_calls.get() + 1);
        if self.indexed { (*key < self.len).then_some(*key) } else { (0..self.len).find(|&at| self.key(at) == *key) }
    }
}

impl ItemSource<usize> for CountedSource {
    fn indexed_auto_rows(&self) -> bool {
        self.indexed
    }
}

/// A reversed view over a source that scans for keys reads at most a linear number of keys per frame.
#[trial]
fn a_reversed_view_reads_the_callers_keys_with_linear_work() {
    let source = CountedSource { len: 384, indexed: false, key_calls: Cell::new(0), index_calls: Cell::new(0) };
    let shown: Vec<_> = (0..source.len()).rev().collect();
    let seen = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    for _ in 0..3 {
        frames.idle(1, |ui| show(ui, &source, &shown, &seen));
        assert_eq!(source.index_calls.replace(0), 0, "the caller's source receives no index lookups");
        let calls = source.key_calls.replace(0);
        assert!(calls <= 8 * source.len(), "{calls} caller key reads in a frame with {} rows", source.len());
    }
    assert!(seen.into_inner().contains(&(0, 0)), "the last row of the reversed view reads its position in the caller's source");
}

/// A short view without `given_at` reads caller positions from the source's index without reading every caller key.
#[trial]
fn a_short_view_looks_up_caller_positions_in_the_sources_index() {
    let source = CountedSource { len: 384, indexed: true, key_calls: Cell::new(0), index_calls: Cell::new(0) };
    let shown = [383, 200, 400];
    let seen = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    for _ in 0..3 {
        frames.idle(1, |ui| show(ui, &source, &shown, &seen));
        assert!(source.index_calls.replace(0) > 0, "the view looks up caller positions in the index");
        let calls = source.key_calls.replace(0);
        assert!(calls < source.len(), "{calls} caller key reads in a frame with {} source rows", source.len());
        let mut positions = seen.take();
        positions.sort_unstable();
        positions.dedup();
        assert_eq!(positions, [(200, 200), (383, 383), (400, 2)]);
    }
}
