//! A collection whose rows a `RowWindow` places: what is painted while rows are measured late, by any mix of scrolling and
//! changes, and how much of a long list a frame looks at.

use super::kit::{Dismissed, Row};
use craft_behavior::testing::{measure_rows, moved_rows, painted_rows};
use craft_behavior::{
    ContentHash, DisplayOrder, ExtentIndex, ExtentKey, ExtentLayout, ItemSource, ListWindow, MeasureId, Overscan, RowEntry, RowExtent, RowWindow,
    Selection, SelectionModel as _,
};
use craft_ui::contract::{
    Collection, CollectionEvent, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, PaintUi, PlaceholderRow, Props as _,
    Role, SelectMode, ShowCollection as _, Sizing,
};
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Frames, input, pointer, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Event, Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};

const ORIGIN: Pos2 = Pos2::new(10.0, 10.0);
const VIEW: Vec2 = Vec2::new(300.0, 400.0);
const GUESS: f32 = 48.0;
/// The bar's lane: a point in it is on the track.
const LANE: f32 = 4.0;

/// Entries whose heights hang on their key and the width, and are asked for one by one.
struct Log {
    keys: Vec<u64>,
    /// How often the pass asked for the key of an entry.
    reads: Cell<usize>,
}

impl Log {
    fn new(rows: u64) -> Self {
        Log { keys: (0..rows).collect(), reads: Cell::new(0) }
    }

    /// Whole points, so that the places in a list of any length are exact.
    fn height(&self, at: usize, width: f32) -> f32 {
        let letters = 40 + self.keys[at].wrapping_mul(2_654_435_761) % 300;
        20.0 + 18.0 * (letters as f32 * 8.0 / width).ceil()
    }
}

impl DisplayOrder<u64> for Log {
    fn len(&self) -> usize {
        self.keys.len()
    }

    fn key(&self, at: usize) -> u64 {
        self.reads.set(self.reads.get() + 1);
        self.keys[at]
    }
}

impl ItemSource<u64> for Log {
    fn extent(&self, _: usize, _: &ExtentKey) -> RowExtent {
        RowExtent::Pending { guess: GUESS }
    }

    fn content(&self, at: usize) -> Option<ContentHash> {
        Some(ContentHash(u128::from(self.keys[at]) + 1))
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
    type Item<'r> = Row;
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
        self.measure.map(|measure| ExtentKey::new(width, 1.0, measure))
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
    skeletons: Vec<Rect>,
    /// The fonts, if they have a name.
    measure: Option<MeasureId>,
    selection: Selection<u64>,
    /// The row under the pointer.
    hovered: Option<u64>,
}

impl Rig {
    fn new(rows: u64, list: ListWindow<u64>) -> Self {
        Rig {
            frames: Frames::new(),
            source: Log::new(rows),
            window: RowWindow::new(list),
            items: CollectionProps::new().select(SelectMode::Multi),
            view: VIEW,
            rows: Vec::new(),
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
                };
                let out = list.id_salt("log").show_items(ui, &*source, &mut |key, cx| {
                    rows.borrow_mut().push((*key, f64::from(cx.rect.top() - ORIGIN.y), cx.rect.height()));
                    Row::new()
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
        self.rows = rows.into_inner();
        self.rows.sort_by(|a, b| a.1.total_cmp(&b.1));
        self.skeletons = skeletons.into_inner();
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

    /// The rows that show in the view.
    fn seen(&self) -> Vec<(u64, f64, f32)> {
        let bottom = f64::from(self.view.y);
        self.rows.iter().filter(|(_, top, height)| *top < bottom && top + f64::from(*height) > 0.0).copied().collect()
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
        rig.ready();
        let mut counts = Vec::new();
        let mut step = |rig: &mut Rig, events: Vec<Event>| {
            rig.source.reads.set(0);
            rig.frame(events);
            counts.push((rig.source.reads.get(), rig.rows.len() + rig.skeletons.len()));
        };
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
    rig.frame(Vec::new());
    assert_eq!(rig.seen(), before, "the last frame stays while the rows are measured");
    rig.ready();
    assert_ne!(rig.seen(), before);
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
        rig.ready();
        let mut next = 10_000;
        // Whether the last move of the person is on screen: it may wait until the rows it comes to are measured.
        let (mut arrived, mut was_at_an_end, mut checks) = (true, true, 0);
        for step in 0..250 {
            let before = rig.seen();
            let at_an_end = |rig: &Rig| rig.window.list().at_end() || rig.window.list().offset() <= 0.0;
            arrived |= !rig.window.is_busy();
            let mut held = true;
            match random(10) {
                0 | 1 => {
                    rig.wheel(random(1_200) as f32 - 600.0);
                    arrived = false;
                }
                2 => {
                    let grip = Pos2::new(ORIGIN.x + VIEW.x - LANE, ORIGIN.y + random(VIEW.y as u64 - 10) as f32 + 5.0);
                    rig.frame(vec![pointer::moved(grip), pointer::press(grip)]);
                    rig.frame(vec![pointer::moved(grip + Vec2::new(0.0, random(200) as f32 - 100.0))]);
                    rig.frame(vec![pointer::release(grip)]);
                    arrived = false;
                }
                3 => {
                    let (at, gone) = (random(rig.source.keys.len() as u64) as usize, random(4) as usize);
                    let to = (at + gone).min(rig.source.keys.len());
                    let new: Vec<u64> = (0..random(5)).map(|nth| next + nth).collect();
                    next += 10;
                    // A row in view that goes takes its room with it.
                    held &= rig.source.keys[at..to].iter().all(|key| !before.iter().any(|row| row.0 == *key));
                    held &= at == 0 || !before.iter().any(|row| row.0 == rig.source.keys[at - 1]);
                    rig.source.keys.splice(at..to, new.iter().copied());
                    rig.window.list_mut().splice(at..to, new.into_iter().map(|key| RowEntry::pending(key, GUESS)));
                    rig.frame(Vec::new());
                }
                4 => {
                    rig.view.x = 200.0 + random(10) as f32 * 20.0;
                    rig.frame(Vec::new());
                    arrived = false;
                }
                5 => {
                    let key = rig.source.keys[random(rig.source.keys.len() as u64) as usize];
                    rig.window.list_mut().reveal(&key, craft_behavior::RevealAlign::Nearest);
                    rig.frame(Vec::new());
                    arrived = false;
                }
                _ => {
                    rig.work(1 + random(6) as usize);
                    rig.frame(Vec::new());
                }
            }
            let after = rig.seen();
            let ended = std::mem::replace(&mut was_at_an_end, at_an_end(&rig));
            if held && arrived && !ended && !was_at_an_end {
                checks += 1;
                let first =
                    |rows: &[(u64, f64, f32)]| rows.first().map_or(0, |row| rig.source.keys.iter().position(|key| *key == row.0).unwrap_or(0));
                let (was, is) = (painted_rows(first(&before), before.clone()), painted_rows(first(&after), after.clone()));
                let moved = moved_rows(&was, &is, 0.0..f64::from(VIEW.y));
                assert!(moved.is_empty(), "seed {seed}, step {step}: {moved:?} moved, {before:?} to {after:?}");
            }
        }
        assert!(checks > 20, "seed {seed} compared {checks} frames");
    }
}
