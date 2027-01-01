//! A collection whose rows a `RowWindow` places: what is painted while rows are measured late, by any mix of scrolling and
//! changes, and how much of a long list a frame looks at.

use super::kit::{Dismissed, RowOut};
use craft_behavior::testing::{measure_rows, moved_rows, painted_rows};
use craft_behavior::{
    ContentHash, DisplayOrder, ExtentIndex, ExtentKey, ExtentLayout, FacesNow, ItemSource, ListWindow, MeasureId, MeasuredExtent, Overscan, Proposal,
    RowEntry, RowExtent, RowWindow, Selection, SelectionModel as _,
};
use craft_ui::contract::{
    Collection, CollectionEvent, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, MeasureCx, PaintUi, PlaceholderRow,
    Props as _, Role, SelectMode, ShowCollection as _, Sizing,
};
use craft_ui::primitives::PaintShape;
use craft_ui::style::{DataColor, StyleCx};
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Frames, input, pointer, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Color32, CornerRadius, Event, Key, Modifiers, Pos2, Rect, Shape, Ui, Vec2};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

const ORIGIN: Pos2 = Pos2::new(10.0, 10.0);
const VIEW: Vec2 = Vec2::new(300.0, 400.0);
const GUESS: f32 = 48.0;
/// The bar's lane: a point in it is on the track.
const LANE: f32 = 4.0;

/// Who measures a row that comes into view.
#[derive(Clone, Copy, PartialEq)]
enum Measures {
    /// The worker, as each row is slow. One that is on screen is measured in the frame all the same.
    Worker,
    /// The source, in the frame.
    Source,
    /// The collection, by the item it builds.
    Item,
}

/// The height of a row by its key, how often it was written, and the width. Whole points, so that the places in a list of any
/// length are exact.
fn height(key: u64, written: u32, width: f32) -> f32 {
    let letters = 40 + key.wrapping_mul(2_654_435_761) % 300 + 90 * u64::from(written);
    20.0 + 18.0 * (letters as f32 * 8.0 / width).ceil()
}

/// Entries whose heights hang on their key and the width, and are asked for one by one.
struct Log {
    keys: Vec<u64>,
    written: HashMap<u64, u32>,
    /// The faces that came. Each makes every row a point higher, without a word of the source.
    faces: u16,
    measures: Measures,
    /// How often the pass asked anything of an entry.
    reads: Cell<usize>,
}

impl Log {
    fn new(rows: u64) -> Self {
        Log { keys: (0..rows).collect(), written: HashMap::new(), faces: 0, measures: Measures::Worker, reads: Cell::new(0) }
    }

    fn written(&self, key: u64) -> u32 {
        self.written.get(&key).copied().unwrap_or(0)
    }

    fn height(&self, at: usize, width: f32) -> f32 {
        height(self.keys[at], self.written(self.keys[at]), width) + f32::from(self.faces)
    }

    fn count(&self) {
        self.reads.set(self.reads.get() + 1);
    }
}

impl DisplayOrder<u64> for Log {
    fn len(&self) -> usize {
        self.keys.len()
    }

    fn key(&self, at: usize) -> u64 {
        self.count();
        self.keys[at]
    }

    /// As one with an index.
    fn index_of(&self, key: &u64) -> Option<usize> {
        self.count();
        self.keys.iter().position(|row| row == key)
    }

    fn enabled(&self, _: usize) -> bool {
        self.count();
        true
    }

    fn text(&self, _: usize) -> Option<Cow<'_, str>> {
        self.count();
        None
    }
}

impl ItemSource<u64> for Log {
    fn extent(&self, _: usize, _: &ExtentKey) -> RowExtent {
        self.count();
        RowExtent::Pending { guess: GUESS }
    }

    fn content(&self, at: usize) -> Option<ContentHash> {
        self.count();
        let key = self.keys[at];
        Some(ContentHash(u128::from(key) + 1 + (u128::from(self.written(key)) << 64)))
    }

    fn is_slow(&self, _: usize) -> bool {
        self.measures == Measures::Worker
    }

    fn measure_extent(&self, at: usize, key: &ExtentKey) -> Option<MeasuredExtent> {
        (self.measures != Measures::Item).then(|| self.height(at, key.width()).into())
    }
}

/// A row that fills its place with a colour that names it, so that what is on screen can be read from the shapes.
#[derive(craft_ui::contract::Component)]
struct Slab {
    #[common]
    common: Common,
    key: u64,
    written: u32,
    faces: u16,
}

impl Slab {
    fn height(&self, width: f32) -> f32 {
        height(self.key, self.written, width) + f32::from(self.faces)
    }
}

impl Component for Slab {
    const ROLE: Role = Role::LIST_ITEM;
    type Style = PlainStyle;
    type Output = RowOut;

    fn style(_: &StyleCx<'_>, _: SlabStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let width = if let Proposal::Width(width) = cx.proposal { width } else { VIEW.x };
        Vec2::new(width, self.height(width))
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        // It paints as high as it is by itself, which is not the height a held row has.
        let own = Rect::from_min_size(cx.rect.min, Vec2::new(cx.rect.width(), self.height(cx.rect.width()).max(cx.rect.height())));
        ui.draw().data_fill(&PaintShape::Rect(own, CornerRadius::ZERO), DataColor::new(color(self.key)));
    }

    fn finish(self, cx: Cx<'_, Self>) -> RowOut {
        RowOut { response: cx.response.clone(), event: None }
    }
}

fn color(key: u64) -> Color32 {
    let [red, green, blue, ..] = key.to_le_bytes();
    Color32::from_rgb(red, green, blue)
}

/// The rectangles in `shape`, with their colours.
fn rects(shape: &Shape, found: &mut Vec<(Rect, Color32)>) {
    match shape {
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| rects(shape, found)),
        Shape::Rect(rect) => found.push((rect.rect, rect.fill)),
        _ => {}
    }
}

#[derive(craft_ui::contract::Component)]
#[component(collection)]
struct LogList<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
    window: &'a mut RowWindow<u64>,
    skeletons: &'a RefCell<Vec<Rect>>,
    measure: Option<MeasureId>,
    faces: u16,
}

impl Component for LogList<'_> {
    const ROLE: Role = Role::LIST;
    type Style = PlainStyle;
    type Output = CollectionResponse<u64, Dismissed>;

    fn style(_: &StyleCx<'_>, _: LogListStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for LogList<'_> {
    type Key = u64;
    type ItemLayout = ExtentLayout;
    type Selection = Selection<u64>;
    type Item<'r> = Slab;
    type ItemEvent = Dismissed;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn item_layout(&self, _: &dyn ItemSource<u64>, width: f32, _: &StyleCx<'_>) -> ExtentLayout {
        ExtentLayout::new(ExtentIndex::default(), width)
    }

    fn window(&mut self) -> Option<&mut RowWindow<u64>> {
        Some(&mut *self.window)
    }

    fn extent_key(&self, _: &Ui, width: f32) -> Option<ExtentKey> {
        self.measure.map(|measure| ExtentKey::new(width, 1.0, measure).faces(FacesNow::new(0, 0, u64::from(self.faces))))
    }

    fn paint_placeholder(&mut self, _: &mut PaintUi<'_>, _: &Cx<'_, Self>, row: PlaceholderRow) {
        self.skeletons.borrow_mut().push(row.rect);
    }
}

/// A list on screen, with what its last frame painted.
struct Rig {
    frames: Frames,
    source: Log,
    window: RowWindow<u64>,
    items: CollectionProps,
    view: Vec2,
    /// The rows the last frame built, by position, with their tops and heights in the view.
    rows: Vec<(u64, f64, f32)>,
    /// Those of them that it painted.
    shown: Vec<u64>,
    skeletons: Vec<Rect>,
    /// The fonts, if they have a name.
    measure: Option<MeasureId>,
    selection: Selection<u64>,
    /// The row under the pointer.
    hovered: Option<u64>,
}

impl Rig {
    fn new(rows: u64, list: ListWindow<u64>) -> Self {
        let mut frames = Frames::new();
        frames.record_paint();
        Rig {
            frames,
            source: Log::new(rows),
            window: RowWindow::new(list),
            items: CollectionProps::new().select(SelectMode::Multi),
            view: VIEW,
            rows: Vec::new(),
            shown: Vec::new(),
            skeletons: Vec::new(),
            measure: Some(MeasureId(1)),
            selection: Selection::default(),
            hovered: None,
        }
    }

    fn frame(&mut self, events: Vec<Event>) {
        let Rig { frames, source, window, items, view, measure, .. } = self;
        let (rows, skeletons) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let (changes, hovered) = (RefCell::new(Vec::new()), Cell::new(None));
        frames.frame(events, |ui| {
            rows.borrow_mut().clear();
            skeletons.borrow_mut().clear();
            in_region(ui, Rect::from_min_size(ORIGIN, *view), |ui| {
                let list = LogList {
                    common: Common::new(),
                    props: ContainerProps::new().sizing(Sizing::Fill),
                    items: items.clone(),
                    window: &mut *window,
                    skeletons: &skeletons,
                    measure: *measure,
                    faces: source.faces,
                };
                let out = list.id_salt("log").show_items(ui, &*source, &mut |key, cx| {
                    rows.borrow_mut().push((*key, cx.rect));
                    Slab { common: Common::new(), key: *key, written: source.written(*key), faces: source.faces }
                });
                hovered.set(out.hovered);
                changes.borrow_mut().extend(out.events.into_iter().filter_map(|event| match event {
                    CollectionEvent::Selection { change, .. } => Some(change),
                    _ => None,
                }));
            });
        });
        changes.into_inner().into_iter().for_each(|change| self.selection.apply(change));
        self.hovered = hovered.get();
        self.skeletons = skeletons.into_inner();
        self.look(&rows.into_inner());
    }

    /// Takes the rows on screen from what the frame painted, and holds them against `built`, the rows it built: each row that
    /// lies in the view shows there from its top edge to its lower edge, and nothing of a row shows elsewhere, over another
    /// row or over a placeholder.
    fn look(&mut self, built: &[(u64, Rect)]) {
        let mut shapes = Vec::new();
        let mut paint = self.frames.take_paint().unwrap_or_default();
        paint.textures_delta.clear();
        for clipped in &paint.shapes {
            let mut found = Vec::new();
            rects(&clipped.shape, &mut found);
            shapes.extend(found.into_iter().map(|(rect, color)| (rect, color, rect.intersect(clipped.clip_rect))));
        }
        let view = Rect::from_min_size(ORIGIN, self.view);
        // The items a frame measures are built too, before the row that is shown, at the corner of the window.
        let latest: HashMap<u64, Rect> = built.iter().copied().filter(|(_, place)| place.left() > 0.0).collect();
        let mut shown: Vec<(u64, Rect)> = Vec::new();
        self.rows.clear();
        for (key, place) in latest {
            let painted =
                shapes.iter().rev().find(|(rect, fill, _)| *fill == color(key) && rect.width() > 100.0 && rect.min.distance(place.min) < 1.0);
            let seen = painted.map(|(.., seen)| *seen).filter(Rect::is_positive);
            if let Some(seen) = seen {
                assert!(view.expand(0.5).contains_rect(seen), "row {key} shows at {seen:?}, outside {view:?}");
                let whole = place.intersect(view);
                assert!(
                    (seen.top() - whole.top()).abs() < 1.0 && (seen.bottom() - whole.bottom()).abs() < 1.0,
                    "row {key} at {place:?} shows at {seen:?}"
                );
                shown.push((key, seen));
            } else if place.intersect(view).height() > 1.0 {
                // Kept alive only: something else stands in its place.
                let is_covered = self.skeletons.iter().any(|skeleton| skeleton.intersects(place));
                assert!(is_covered || self.window.is_busy(), "row {key} at {place:?} is not painted");
            }
            // Heights are whole points: what the sums on screen round off would make one of two equal rows the larger.
            self.rows.push((key, f64::from(place.top() - ORIGIN.y), place.height().round()));
        }
        self.rows.sort_by(|a, b| a.1.total_cmp(&b.1));
        shown.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
        for pair in shown.windows(2) {
            assert!(pair[0].1.bottom() <= pair[1].1.top() + 1.0, "{:?} lies over {:?}", pair[0], pair[1]);
        }
        for skeleton in &self.skeletons {
            for (key, seen) in &shown {
                assert!(!skeleton.shrink(1.0).intersects(*seen), "row {key} at {seen:?} lies over the placeholder at {skeleton:?}");
            }
        }
        self.shown = shown.into_iter().map(|(key, _)| key).collect();
    }

    /// Events and frames, each a while after the one before, until all in view is there.
    fn settle(&mut self) {
        for _ in 0..40 {
            if !self.window.is_busy() {
                return;
            }
            self.work(20);
            self.frame(Vec::new());
        }
        panic!("the rows never came");
    }

    fn work(&mut self, most: usize) -> usize {
        let Rig { source, window, .. } = self;
        measure_rows(window, &*source, most, |at, key| source.height(at, key.width()))
    }

    /// Frames with a worker between them until every row in view and near it is measured.
    fn ready(&mut self) {
        for _ in 0..10 {
            self.frame(Vec::new());
            self.work(50);
        }
        self.frame(Vec::new());
        assert!(!self.window.is_busy() && self.skeletons.is_empty(), "the rows never came");
    }

    /// The rows that are painted in the view.
    fn seen(&self) -> Vec<(u64, f64, f32)> {
        self.rows.iter().filter(|row| self.shown.contains(&row.0)).copied().collect()
    }

    fn key(&mut self, key: Key) {
        self.frame(vec![input::key_press(key, Modifiers::NONE)]);
    }

    /// A press and release on row `key`.
    fn click(&mut self, key: u64) {
        let at = self.place(key).center();
        self.frame(vec![pointer::moved(at)]);
        self.frame(vec![pointer::press(at)]);
        self.frame(vec![pointer::release(at)]);
    }

    /// Where row `key` is on screen.
    fn place(&self, key: u64) -> Rect {
        let (_, top, height) = self.rows.iter().find(|row| row.0 == key).copied().unwrap_or_else(|| panic!("row {key} is not built"));
        Rect::from_min_size(ORIGIN + Vec2::new(0.0, top as f32), Vec2::new(self.view.x - 40.0, height))
    }

    fn wheel(&mut self, dy: f32) {
        self.frame(vec![pointer::moved(ORIGIN + VIEW / 2.0), pointer::wheel(dy)]);
    }

    fn last_bottom(&self) -> f64 {
        self.rows.last().map_or(0.0, |(_, top, height)| top + f64::from(*height))
    }
}

fn list() -> ListWindow<u64> {
    ListWindow::new(f64::from(VIEW.y), Overscan::new(200.0, 200.0))
}

/// Rows that are not measured are room for a placeholder, and no nodes, on a busy list; once they are measured the rows
/// show there, by their place among all rows.
#[trial]
fn rows_show_only_once_they_are_measured() {
    let mut rig = Rig::new(1000, list());
    rig.frame(Vec::new());
    assert!(rig.rows.is_empty() && !rig.skeletons.is_empty(), "nothing is known of the first rows");
    let tree = rig.frames.tree();
    let busy = |tree: &craft_ui::testing::access::AccessTree| {
        tree.update().nodes.iter().any(|(_, node)| node.role() == egui::accesskit::Role::List && node.is_busy())
    };
    assert!(tree.with_role(Role::LIST_ITEM).is_empty() && busy(&tree));

    rig.ready();
    let tree = rig.frames.tree();
    let rows = tree.with_role(Role::LIST_ITEM);
    assert_eq!(rows.len(), rig.rows.len(), "the built rows are the nodes");
    assert!(!busy(&tree));
    let mut places: Vec<_> = rows.into_iter().filter_map(|row| tree.position_of(row)).collect();
    places.sort_unstable();
    assert_eq!(places, (0..rig.rows.len()).map(|at| (at, 1000)).collect::<Vec<_>>());
}

/// A frame reads as much of the list with a thousand times the rows: scrolled, with a row more, revealed far away, and at
/// another width.
#[trial]
fn a_frame_looks_at_the_rows_near_the_view_only() {
    let count = |rows: u64| {
        let mut rig = Rig::new(rows, list());
        let mut counts = Vec::new();
        let mut step = |rig: &mut Rig, events: Vec<Event>| {
            rig.source.reads.set(0);
            rig.frame(events);
            counts.push((rig.source.reads.get(), rig.rows.len() + rig.skeletons.len()));
        };
        step(&mut rig, Vec::new());
        rig.ready();
        step(&mut rig, Vec::new());
        step(&mut rig, vec![pointer::moved(ORIGIN + VIEW / 2.0), pointer::wheel(-90.0)]);
        let end = rig.source.keys.len();
        rig.source.keys.push(9_999_999);
        rig.window.list_mut().splice(end..end, [RowEntry::pending(9_999_999, GUESS)]);
        step(&mut rig, Vec::new());
        rig.window.list_mut().reveal(&(rows / 2), craft_behavior::RevealAlign::Center);
        step(&mut rig, Vec::new());
        rig.ready();
        // With a lead and a selected row, deep in the list.
        rig.click(rows / 2);
        assert_eq!(rig.selection.items, [rows / 2]);
        step(&mut rig, Vec::new());
        step(&mut rig, vec![input::key_press(Key::PageDown, Modifiers::NONE)]);
        rig.ready();
        rig.view.x -= 40.0;
        step(&mut rig, Vec::new());
        step(&mut rig, vec![input::key_press(Key::End, Modifiers::NONE)]);
        rig.ready();
        // With all rows selected.
        rig.frame(vec![input::key_press(Key::Home, Modifiers::SHIFT)]);
        assert_eq!(rig.selection.items.len(), rig.source.keys.len());
        rig.ready();
        step(&mut rig, Vec::new());
        step(&mut rig, vec![pointer::moved(ORIGIN + VIEW / 2.0), pointer::wheel(90.0)]);
        // A row is written, and rows come at both ends, without a word.
        rig.source.written.insert(9_999_999, 3);
        step(&mut rig, Vec::new());
        rig.source.keys.extend(10_000_000..10_000_003);
        step(&mut rig, Vec::new());
        rig.source.keys.splice(0..0, 11_000_000..11_000_100);
        step(&mut rig, Vec::new());
        counts
    };
    let (short, long) = (count(1_000), count(1_000_000));
    for (step, (short, long)) in short.iter().zip(&long).enumerate() {
        assert!(long.0 <= short.0 * 2 + 50 && long.1 <= short.1 * 2 + 20, "step {step}: {short:?} of 1,000 rows and {long:?} of 1,000,000");
    }
}

/// The last of very many rows ends at the view's end, to the point.
#[trial]
fn the_last_of_very_many_rows_measured_late_ends_at_the_views_end() {
    let mut rig = Rig::new(600_000, list().end_anchored());
    rig.ready();
    assert!(rig.window.list().total() > 2.5e7, "past what an f32 holds");
    assert_eq!(rig.rows.last().map(|row| row.0), Some(599_999));
    assert_eq!(rig.last_bottom(), f64::from(VIEW.y));
}

/// A held thumb stays under the pointer while the rows it comes to are measured, and nothing moves when it is let go.
#[trial]
fn a_held_thumb_goes_as_far_as_the_pointer_does() {
    let mut rig = Rig::new(5_000, list());
    rig.ready();
    let grip = Pos2::new(ORIGIN.x + VIEW.x - LANE, ORIGIN.y + 5.0);
    rig.frame(vec![pointer::moved(grip)]);
    rig.frame(vec![pointer::press(grip)]);
    let half = grip + Vec2::new(0.0, VIEW.y / 2.0);
    rig.frame(vec![pointer::moved(half)]);
    let share = rig.window.list().thumb().0;
    assert!((0.4..0.6).contains(&share), "the pointer is half way down, the thumb at {share}");
    rig.ready();
    assert_eq!(rig.window.list().thumb().0, share);
    let before = rig.seen();
    rig.frame(vec![pointer::release(half)]);
    rig.frame(Vec::new());
    assert_eq!(rig.seen(), before);
    // A press that never moves lets go too.
    rig.frame(vec![pointer::press(half)]);
    assert!(rig.window.is_thumb_held());
    rig.frame(vec![pointer::release(half)]);
    rig.frame(Vec::new());
    assert!(!rig.window.is_thumb_held());
    assert_eq!(rig.seen(), before);
}

/// Placeholders give way to rows one by one, and a row that is there stays where it came.
#[trial]
fn rows_that_come_in_place_of_placeholders_move_no_other() {
    let mut rig = Rig::new(5_000, list());
    rig.ready();
    rig.window.list_mut().reveal(&2_500, craft_behavior::RevealAlign::Center);
    rig.frame(Vec::new());
    assert!(!rig.skeletons.is_empty(), "far from all that is measured");
    let mut mixed = 0;
    for _ in 0..40 {
        let before = rig.seen();
        rig.work(1);
        rig.frame(Vec::new());
        for row in &before {
            assert!(rig.rows.contains(row), "{row:?} is not among {:?}", rig.rows);
        }
        mixed += usize::from(!before.is_empty() && !rig.skeletons.is_empty());
    }
    assert!(mixed > 0 && rig.skeletons.is_empty());
}

/// The keys move the lead by what the view holds, past rows that are not measured, and the row it comes to is shown whole
/// once it is. Home and End come to the ends.
#[trial]
fn the_keys_reach_rows_that_are_not_measured_yet() {
    let mut rig = Rig::new(3_000, list());
    rig.ready();
    rig.click(3);
    assert_eq!(rig.selection.items, [3]);
    let mut from = 3;
    for _ in 0..12 {
        rig.key(Key::PageDown);
        rig.ready();
        let &[to] = rig.selection.items.as_slice() else { panic!("{:?} are selected", rig.selection.items) };
        let (row, view) = (rig.place(to), Rect::from_min_size(ORIGIN, VIEW));
        assert!(row.top() >= view.top() - 0.1 && row.bottom() <= view.bottom() + 0.1, "row {to} at {row:?}");
        let passed: f32 = (from..to).map(|at| rig.source.height(at as usize, VIEW.x)).sum();
        assert!(to > from && passed < VIEW.y * 1.7, "from {from} to {to}, {passed} points");
        from = to;
    }
    rig.key(Key::End);
    rig.ready();
    assert_eq!((rig.selection.items.as_slice(), rig.last_bottom()), ([2_999].as_slice(), f64::from(VIEW.y)));
    rig.key(Key::Home);
    rig.ready();
    assert_eq!((rig.selection.items.as_slice(), rig.rows.first().map(|row| row.1)), ([0].as_slice(), Some(0.0)));
}

/// The lead's row stays built while it is scrolled out of view, where it paints nothing, and an arrow from there comes back
/// to the row after it.
#[trial]
fn the_leads_row_lives_on_out_of_view_and_an_arrow_comes_back_to_it() {
    let mut rig = Rig::new(3_000, list());
    rig.ready();
    rig.click(3);
    rig.window.list_mut().reveal(&2_000, craft_behavior::RevealAlign::Start);
    rig.ready();
    assert!(rig.seen().iter().all(|row| row.0 >= 2_000), "{:?}", rig.seen());
    rig.key(Key::ArrowDown);
    rig.ready();
    assert_eq!(rig.selection.items, [4]);
    assert!(rig.seen().iter().any(|row| row.0 == 4), "{:?}", rig.seen());
}

/// Where a placeholder stands for the lead's row, the pointer finds no row.
#[trial]
fn a_placeholder_is_no_row_under_the_pointer() {
    let mut rig = Rig::new(3_000, list());
    rig.ready();
    rig.click(3);
    rig.window.list_mut().reveal(&2_000, craft_behavior::RevealAlign::Start);
    rig.ready();
    rig.view.x -= 60.0;
    rig.ready();
    rig.window.list_mut().reveal(&0, craft_behavior::RevealAlign::Start);
    // Longer than the last frame stays.
    (0..20).for_each(|_| rig.frame(Vec::new()));
    let over = rig.skeletons[3].center();
    rig.frame(vec![pointer::moved(over)]);
    rig.frame(Vec::new());
    assert!(rig.window.is_busy() && rig.hovered.is_none(), "{:?} is under the pointer", rig.hovered);
    rig.ready();
    assert!(rig.hovered.is_some());
}

/// End goes to the end, so a list that can follow its end does from there on.
#[trial]
fn the_end_key_follows_the_end_again() {
    let mut rig = Rig::new(3_000, list().end_anchored());
    rig.ready();
    rig.click(2_999);
    rig.key(Key::Home);
    rig.ready();
    assert!(!rig.window.list().follows_end());
    rig.key(Key::End);
    rig.ready();
    assert!(rig.window.list().follows_end());
}

/// A press picks the row the person sees under the pointer, also in a frame that shows the list elsewhere.
#[trial]
fn a_press_picks_the_row_that_was_seen_there() {
    let mut rig = Rig::new(3_000, list());
    rig.ready();
    rig.window.list_mut().reveal(&1_000, craft_behavior::RevealAlign::Start);
    rig.ready();
    let row = rig.seen()[2];
    let at = rig.place(row.0).center();
    rig.frame(vec![pointer::moved(at)]);
    rig.window.list_mut().scroll_by(-120.0);
    rig.frame(vec![pointer::press(at)]);
    rig.frame(vec![pointer::release(at)]);
    assert_eq!(rig.selection.items, [row.0]);
}

/// A width the list had before brings the heights back at once: nothing is measured, and nothing waits.
#[trial]
fn a_width_that_comes_back_needs_no_measuring() {
    let mut rig = Rig::new(3_000, list());
    rig.ready();
    let before = rig.seen();
    rig.view.x -= 60.0;
    rig.ready();
    assert_ne!(rig.seen(), before);
    // What is slow comes from the worker only, unless it is known.
    rig.view.x += 60.0;
    rig.frame(Vec::new());
    assert!(!rig.window.is_busy());
    assert_eq!(rig.seen(), before);
}

/// Fonts without a name measure nothing: the rows there are stay, and a list that has none yet is busy and asks for a frame.
#[trial]
fn a_list_waits_for_fonts_that_have_a_name() {
    let mut rig = Rig::new(100, list());
    rig.measure = None;
    // Past the first frames, which ask for others anyway.
    (0..10).for_each(|_| rig.frame(Vec::new()));
    assert!(rig.rows.is_empty() && rig.skeletons.is_empty());
    assert!(rig.frames.repaint_requested());
    rig.measure = Some(MeasureId(1));
    rig.ready();
    let before = rig.seen();
    assert!(!before.is_empty());
    rig.measure = None;
    rig.frame(Vec::new());
    assert_eq!(rig.seen(), before);
}

/// A sweep held at the view's edge goes on through rows as they are measured, and takes every row it passes.
#[trial]
fn a_sweep_held_at_the_edge_takes_the_rows_that_come() {
    let mut rig = Rig::new(400, list());
    rig.items = CollectionProps::new().select(SelectMode::Multi).marquee(true);
    rig.source.keys.truncate(3);
    rig.ready();
    // It starts in the empty space below three rows; more come while it is held.
    let below = ORIGIN + Vec2::new(60.0, rig.last_bottom() as f32 + 20.0);
    assert!(below.y < ORIGIN.y + VIEW.y, "there is room below the rows");
    rig.frame(vec![pointer::moved(below)]);
    rig.frame(vec![pointer::press(below)]);
    let edge = ORIGIN + Vec2::new(60.0, VIEW.y - 4.0);
    rig.frame(vec![pointer::moved(edge)]);
    rig.source.keys.extend(3..400);
    rig.window.list_mut().splice(3..3, (3..400).map(|key| RowEntry::pending(key, GUESS)));
    for step in 0..400 {
        if step == 200 {
            // Rows that come above move none of the corners.
            rig.source.keys.splice(0..0, 900..905);
            rig.window.list_mut().splice(0..0, (900..905).map(|key| RowEntry::pending(key, GUESS)));
        }
        rig.frame(Vec::new());
        rig.work(10);
    }
    let last = rig.seen().last().map_or(0, |row| row.0);
    assert!(last > 10, "it scrolled to {last}");
    let taken = &rig.selection.items;
    let first = taken.first().copied().unwrap_or(400);
    assert!(first == 3 && taken.iter().copied().eq(first..first + taken.len() as u64), "{taken:?} without a gap");
    assert!(*taken.last().unwrap_or(&0) + 2 >= last, "{taken:?} up to {last}");
}

/// A list that follows its end does so while rows come and are measured.
#[trial]
fn a_list_at_its_end_follows_what_comes() {
    let mut rig = Rig::new(200, list().end_anchored());
    rig.ready();
    for new in 200..230 {
        rig.source.keys.push(new);
        let end = rig.window.list().len();
        rig.window.list_mut().splice(end..end, [RowEntry::pending(new, GUESS)]);
        rig.frame(Vec::new());
        rig.work(2);
        rig.frame(Vec::new());
        assert!(rig.window.list().follows_end());
        assert_eq!((rig.rows.last().map(|row| row.0), rig.last_bottom()), (Some(new), f64::from(VIEW.y)));
    }
}

/// Any mix of scrolling, the thumb, changes of the rows, other sizes of the view and heights that come late: what the person
/// did not move stays where it was painted.
#[trial]
fn nothing_in_view_moves_but_by_the_person() {
    for seed in 1..=6_u64 {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut random = |below: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % below
        };
        let mut rig = Rig::new(400, list());
        rig.source.measures = [Measures::Worker, Measures::Source, Measures::Item][seed as usize % 3];
        rig.ready();
        let mut next = 10_000;
        let at_an_end = |rig: &Rig| rig.window.list().at_end() || rig.window.list().offset() <= 0.0;
        // How many frames came by no move of the person, and how many of them were compared with the one before.
        let (mut frames, mut checks) = (0, 0);
        // What was on screen before the first of some new widths, which hold the same row until one in view changes.
        let mut first_width: Option<Vec<(u64, f64, f32)>> = None;
        for step in 0..250 {
            // The frames until the last move of the person is on screen are not compared: the rows it comes to may not be
            // measured yet.
            let (moves, from) = (random(10), rig.seen());
            if moves < 2 || at_an_end(&rig) {
                match moves {
                    0 => rig.wheel(random(1_200) as f32 - 600.0),
                    1 => {
                        let grip = Pos2::new(ORIGIN.x + rig.view.x - LANE, ORIGIN.y + random(VIEW.y as u64 - 10) as f32 + 5.0);
                        rig.frame(vec![pointer::moved(grip), pointer::press(grip)]);
                        rig.frame(vec![pointer::moved(grip + Vec2::new(0.0, random(200) as f32 - 100.0))]);
                        rig.frame(vec![pointer::release(grip)]);
                    }
                    _ => {
                        let key = rig.source.keys[random(rig.source.keys.len() as u64) as usize];
                        rig.window.list_mut().reveal(&key, craft_behavior::RevealAlign::Nearest);
                        rig.frame(Vec::new());
                    }
                }
                rig.settle();
                // A thumb that comes back to where it was pressed moved nothing.
                if rig.seen() != from {
                    first_width = None;
                }
            }
            let was_at_an_end = at_an_end(&rig);
            let mut held = true;
            let change = random(6);
            let before = rig.seen();
            match change {
                0 | 1 => {
                    let (at, gone) = (random(rig.source.keys.len() as u64) as usize, random(4) as usize);
                    let to = (at + gone).min(rig.source.keys.len());
                    let new: Vec<u64> = (0..random(5)).map(|nth| next + nth).collect();
                    next += 10;
                    // A row in view that goes takes its room with it.
                    held &= rig.source.keys[at..to].iter().all(|key| !before.iter().any(|row| row.0 == *key));
                    held &= at == 0 || !before.iter().any(|row| row.0 == rig.source.keys[at - 1]);
                    rig.source.keys.splice(at..to, new.iter().copied());
                    // Now and then nobody tells.
                    if random(3) > 0 {
                        rig.window.list_mut().splice(at..to, new.into_iter().map(|key| RowEntry::pending(key, GUESS)));
                    }
                    rig.frame(Vec::new());
                }
                2 => {
                    // As many as fit a narrower and a wider view.
                    rig.view.x = 200.0 + random(10) as f32 * 20.0;
                    rig.frame(Vec::new());
                    first_width.get_or_insert_with(|| before.clone());
                }
                3 => {
                    // A row in view, or one before it, is written.
                    let near = rig.source.keys.iter().position(|key| before.first().is_some_and(|row| row.0 == *key)).unwrap_or(0);
                    let key = rig.source.keys[(near + random(6) as usize).saturating_sub(1).min(rig.source.keys.len() - 1)];
                    *rig.source.written.entry(key).or_default() += 1;
                    rig.frame(Vec::new());
                }
                _ => {
                    rig.work(1 + random(6) as usize);
                    rig.frame(Vec::new());
                }
            }
            let after = rig.seen();
            frames += 1;
            if held && !was_at_an_end && !at_an_end(&rig) {
                checks += 1;
                let first =
                    |rows: &[(u64, f64, f32)]| rows.first().map_or(0, |row| rig.source.keys.iter().position(|key| *key == row.0).unwrap_or(0));
                let moved = |before: &[(u64, f64, f32)]| {
                    let (was, is) = (painted_rows(first(before), before.to_vec()), painted_rows(first(&after), after.clone()));
                    moved_rows(&was, &is, 0.0..f64::from(VIEW.y))
                };
                let since_width = first_width.as_ref().filter(|_| change == 2);
                assert!(
                    moved(&before).is_empty() || since_width.is_some_and(|before| moved(before).is_empty()),
                    "seed {seed}, step {step}: {:?} moved, {before:?} to {after:?}",
                    moved(&before)
                );
            }
            if change != 2 && before != after {
                first_width = None;
            }
        }
        assert!(checks * 4 > frames * 3, "seed {seed} compared {checks} of {frames} frames");
    }
}

/// A row that the person presses, or has the focus on while they press a key, and that then gets another height or rows
/// after it, stays where it is while the rows that came are measured over several frames, however small it is beside the
/// others in view.
#[trial]
fn a_row_that_is_pressed_stays_while_it_opens() {
    for (measures, by_key) in [(Measures::Worker, false), (Measures::Source, false), (Measures::Item, true), (Measures::Worker, true)] {
        let mut rig = Rig::new(400, list());
        rig.source.measures = measures;
        rig.ready();
        rig.wheel(-4_000.0);
        rig.settle();
        let (mut next, mut smaller) = (10_000, 0);
        for press in 0..24_usize {
            let seen = rig.seen();
            let whole = |row: &&(u64, f64, f32)| row.1 >= 0.0 && row.1 + f64::from(row.2) <= f64::from(VIEW.y);
            let rows: Vec<(u64, f64, f32)> = seen.iter().filter(whole).copied().collect();
            let Some(&(key, top, height)) = rows.get(press % rows.len().max(1)) else {
                rig.wheel(-200.0);
                rig.settle();
                continue;
            };
            smaller += usize::from(seen.iter().any(|row| row.2 > height));
            rig.click(key);
            if by_key {
                // The press itself is long done when the key comes.
                (0..20).for_each(|_| rig.frame(Vec::new()));
                rig.key(Key::Enter);
            }
            let at = rig.source.keys.iter().position(|row| *row == key).unwrap_or_else(|| panic!("row {key} is gone"));
            if press % 3 != 0 {
                *rig.source.written.entry(key).or_default() += 2;
            }
            if press % 3 != 1 {
                rig.source.keys.splice(at + 1..at + 1, next..next + 6);
                next += 6;
            }
            for frame in 0..12 {
                rig.frame(Vec::new());
                let now = rig.seen().iter().find(|row| row.0 == key).map(|row| row.1);
                assert_eq!(now, Some(top), "press {press} on row {key}, frame {frame}, {}", if by_key { "by key" } else { "by pointer" });
                rig.work(2);
            }
            rig.settle();
            rig.wheel(if press % 2 == 0 { -130.0 } else { 90.0 });
            rig.settle();
        }
        assert!(smaller > 8, "{smaller} presses were on a row smaller than another in view");
    }
}

/// While the width changes with every frame, and a row is written with every frame, each frame shows all rows as they are,
/// whoever measures them.
#[trial]
fn a_new_width_and_a_new_text_show_in_the_same_frame() {
    for measures in [Measures::Source, Measures::Item] {
        let mut rig = Rig::new(300, list().end_anchored());
        rig.source.measures = measures;
        rig.frame(Vec::new());
        for step in 0..150_u16 {
            rig.view.x = 420.0 - f32::from(step % 80) * 2.0;
            *rig.source.written.entry(299).or_default() = u32::from(step) / 3;
            rig.frame(Vec::new());
            assert!(!rig.window.is_busy() && rig.skeletons.is_empty(), "step {step}");
            assert_eq!(rig.last_bottom(), f64::from(VIEW.y));
            let seen = rig.seen();
            assert!(!seen.is_empty());
            for (key, _, painted) in seen {
                assert_eq!(painted, height(key, rig.source.written(key), rig.view.x), "row {key}, step {step}");
            }
        }
    }
}

/// Rows that the collection measures by their items show in the first frame, and those of a jump in the frame of the jump.
#[trial]
fn rows_that_nobody_else_measures_are_measured_by_their_items() {
    let mut rig = Rig::new(100_000, list());
    rig.source.measures = Measures::Item;
    rig.frame(Vec::new());
    assert!(!rig.window.is_busy() && !rig.seen().is_empty());
    rig.window.list_mut().reveal(&70_000, craft_behavior::RevealAlign::Center);
    rig.frame(Vec::new());
    assert!(!rig.window.is_busy() && rig.seen().iter().any(|row| row.0 == 70_000));
    rig.wheel(-3_000.0);
    assert!(!rig.window.is_busy() && rig.skeletons.is_empty());
    assert!(rig.rows.iter().all(|row| row.2 == height(row.0, 0, VIEW.x)));
    // An item may show any text, so a face that comes measures it again, but no row that is on screen.
    rig.source.faces = 1;
    let before = rig.seen();
    rig.frame(Vec::new());
    assert_eq!(rig.seen(), before);
    rig.window.list_mut().reveal(&300, craft_behavior::RevealAlign::Start);
    rig.frame(Vec::new());
    assert!(rig.seen().iter().all(|row| row.2 == height(row.0, 0, VIEW.x) + 1.0));
}

/// Where a row that waits comes between two in view, the last frame stays, cut to the heights it had, and asks for the frame
/// that shows a placeholder.
#[trial]
fn a_held_frame_asks_for_the_one_that_ends_it() {
    let mut rig = Rig::new(300, list());
    rig.ready();
    rig.window.list_mut().scroll_by(4_000.0);
    rig.ready();
    let before = rig.seen();
    let second = rig.source.keys.iter().position(|key| *key == before[1].0).unwrap();
    rig.source.keys.insert(second + 1, 5_000);
    // The row before it grows, and is painted higher than its place is.
    rig.source.written.insert(before[1].0, 5);
    rig.source.measures = Measures::Worker;
    rig.frame(Vec::new());
    assert!(rig.window.is_busy() && rig.skeletons.is_empty());
    assert_eq!(rig.seen(), before);
    let delay = rig.frames.repaint_delay().expect("it asks for a frame").as_secs_f64();
    assert!(delay <= 0.2, "in {delay} seconds");
    rig.frames.advance(delay.max(0.2));
    rig.frame(Vec::new());
    assert!(!rig.skeletons.is_empty());
}

/// Escape gives a drag of the thumb up, and the list goes back to where it was pressed.
#[trial]
fn a_thumb_drag_that_is_given_up_goes_back() {
    let mut rig = Rig::new(5_000, list());
    rig.ready();
    rig.window.list_mut().scroll_by(300.0);
    rig.ready();
    let before = rig.seen();
    let grip = Pos2::new(ORIGIN.x + VIEW.x - LANE, ORIGIN.y + 5.0);
    rig.frame(vec![pointer::moved(grip)]);
    rig.frame(vec![pointer::press(grip)]);
    rig.frame(vec![pointer::moved(grip + Vec2::new(0.0, 150.0))]);
    rig.ready();
    assert_ne!(rig.seen(), before);
    rig.key(Key::Escape);
    rig.ready();
    assert!(!rig.window.is_thumb_held());
    assert_eq!(rig.seen(), before);
}

/// A view that gets lower brings a lead at its lower edge back into view, but not in the frame in which the person drags the
/// thumb away.
#[trial]
fn the_thumb_wins_over_a_lead_that_a_lower_view_hides() {
    let run = |drags: bool| {
        let mut rig = Rig::new(3_000, list());
        rig.source.measures = Measures::Source;
        rig.ready();
        let lead = rig.seen().iter().rev().find(|row| row.1 + f64::from(row.2) <= f64::from(VIEW.y)).unwrap().0;
        rig.click(lead);
        let grip = Pos2::new(ORIGIN.x + VIEW.x - LANE, ORIGIN.y + 5.0);
        rig.frame(vec![pointer::moved(grip)]);
        if drags {
            rig.frame(vec![pointer::press(grip)]);
            rig.frame(vec![pointer::moved(grip + Vec2::new(0.0, 60.0))]);
        }
        rig.view.y -= 150.0;
        rig.frame(if drags { vec![pointer::moved(grip + Vec2::new(0.0, 100.0))] } else { Vec::new() });
        rig.frame(Vec::new());
        rig.seen().iter().any(|row| row.0 == lead)
    };
    assert!(run(false), "the lead comes back into the lower view");
    assert!(!run(true), "the list stays under the thumb");
}

/// A sweep scrolls in a band at the edge of the view, whose height does not hang on how high the first row is.
#[trial]
fn a_sweep_scrolls_near_an_edge_only() {
    let mut rig = Rig::new(400, list());
    rig.source.measures = Measures::Source;
    rig.items = CollectionProps::new().select(SelectMode::Multi).marquee(true);
    rig.source.written.insert(0, 6);
    rig.source.keys.truncate(1);
    rig.view.y = 580.0;
    rig.ready();
    let below = ORIGIN + Vec2::new(60.0, rig.last_bottom() as f32 + 20.0);
    rig.frame(vec![pointer::moved(below)]);
    rig.frame(vec![pointer::press(below)]);
    assert!(rig.last_bottom() > 300.0, "the first row is higher than any band");
    rig.source.keys.extend(1..400);
    let sweep = |rig: &mut Rig, from_edge: f32| {
        let before = rig.window.list().offset();
        rig.frame(vec![pointer::moved(ORIGIN + Vec2::new(60.0, rig.view.y - from_edge))]);
        (0..5).for_each(|_| rig.frame(Vec::new()));
        rig.window.list().offset() - before
    };
    assert_eq!(sweep(&mut rig, 200.0), 0.0);
    assert!(sweep(&mut rig, 10.0) > 0.0);
}
