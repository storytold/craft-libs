//! `RowWindow` over a source: what a frame shows while rows are measured late, when the source changes without a word, and
//! when the width changes; and how much of a source a frame reads.

use craft_behavior::testing::{changed_rows, painted_rows};
use craft_behavior::{
    Arranged, AwaitedFaces, ContentHash, DisplayOrder, ExtentKey, FacesNow, ItemLayout as _, ItemSource, ListWindow, MeasureId, MeasureResult,
    MeasuredExtent, MemoryExtentCache, Overscan, Reliance, RowExtent, RowWindow, ScrollPos, Showing,
};
use emath::Pos2;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

const VIEW: f32 = 500.0;
const FRAME: f64 = 1.0 / 60.0;
/// Longer than any frame is held.
const LATER: f64 = 10.0;

fn wide(width: f32) -> ExtentKey {
    ExtentKey::new(width, 1.0, MeasureId(1))
}

/// Rows of texts, each as many lines as its key and the width make it.
struct Rows {
    keys: Vec<u64>,
    /// How often a row was written.
    edits: RefCell<HashMap<u64, u32>>,
    /// Whether the source measures rows itself when it is asked in a frame.
    in_frame: bool,
    /// Whether a frame has no time for any row.
    slow: bool,
    keyed: bool,
    /// The heights the source keeps itself, each with the faces of the key it was measured by.
    kept: Option<RefCell<HashMap<u64, (MeasuredExtent, FacesNow)>>>,
    /// Whether a face is on its way.
    loading: Cell<bool>,
    /// Whether another one is, for the rows that lack two.
    loading_other: Cell<bool>,
    /// Whether the source can paint a row as it was before it was written again.
    paints_earlier: bool,
    /// The rows that the source says are live, if it says that of any.
    live: Option<Vec<u64>>,
    places: HashMap<u64, usize>,
    /// The questions asked of the source.
    reads: Cell<usize>,
    measures: Cell<usize>,
}

impl Rows {
    fn new(rows: u64) -> Self {
        Self {
            keys: (0..rows).collect(),
            edits: RefCell::default(),
            in_frame: false,
            slow: false,
            keyed: true,
            kept: None,
            loading: Cell::new(false),
            loading_other: Cell::new(false),
            paints_earlier: false,
            live: None,
            places: HashMap::new(),
            reads: Cell::new(0),
            measures: Cell::new(0),
        }
    }

    /// Keeps where each row is, until the rows change: for lists that are too long to look for one.
    fn index(&mut self) {
        self.places = self.keys.iter().enumerate().map(|(at, key)| (*key, at)).collect();
    }

    fn count(&self) {
        self.reads.set(self.reads.get() + 1);
    }

    fn write(&self, key: u64) {
        *self.edits.borrow_mut().entry(key).or_default() += 1;
    }

    fn in_frame(self) -> Self {
        Self { in_frame: true, ..self }
    }

    fn edits(&self, key: u64) -> u32 {
        self.edits.borrow().get(&key).copied().unwrap_or(0)
    }

    fn height(&self, key: u64, width: f32) -> f32 {
        let letters = 40 + key.wrapping_mul(2_654_435_761) % 300 + u64::from(self.edits(key)) * 200;
        20.0 + 18.0 * (letters as f32 * 8.0 / width).ceil()
    }

    /// The height by all of `key`. Every fifth row has a character without a face, and one that comes makes the row higher.
    fn measured(&self, key: u64, by: &ExtentKey) -> MeasuredExtent {
        let height = self.height(key, by.width());
        if waits(key) { MeasuredExtent::new(height + by.faces.open as f32, Reliance::Open) } else { height.into() }
    }
}

fn waits(key: u64) -> bool {
    key.is_multiple_of(5)
}

/// Whether the row `key`, one that [`waits`], lacks a second face too.
fn lacks_another(key: u64) -> bool {
    key.is_multiple_of(35)
}

const FACE: u64 = 1;
const OTHER_FACE: u64 = 2;

impl DisplayOrder<u64> for Rows {
    fn len(&self) -> usize {
        self.keys.len()
    }

    fn key(&self, at: usize) -> u64 {
        self.count();
        self.keys[at]
    }

    /// As one that keeps an index does.
    fn index_of(&self, key: &u64) -> Option<usize> {
        self.count();
        if self.places.is_empty() { self.keys.iter().position(|row| row == key) } else { self.places.get(key).copied() }
    }
}

impl ItemSource<u64> for Rows {
    fn extent(&self, at: usize, key: &ExtentKey) -> RowExtent {
        self.count();
        let kept = self.kept.as_ref().and_then(|kept| kept.borrow().get(&self.keys[at]).copied());
        match kept.filter(|(extent, faces)| faces.keep(extent.reliance, &key.faces)) {
            Some((extent, _)) => RowExtent::Exact(extent),
            None => RowExtent::Pending { guess: 60.0 },
        }
    }

    fn is_slow(&self, _: usize) -> bool {
        self.slow
    }

    fn awaited_faces(&self, at: usize) -> AwaitedFaces {
        let key = self.keys[at];
        let faces = [(self.loading.get() && waits(key), FACE), (self.loading_other.get() && lacks_another(key), OTHER_FACE)];
        faces.into_iter().filter(|(is_awaited, _)| *is_awaited).map(|(_, face)| face).collect()
    }

    fn has_painted(&self, _: usize, _: u64) -> bool {
        self.paints_earlier
    }

    fn is_live(&self, at: usize) -> Option<bool> {
        self.live.as_ref().map(|live| live.contains(&self.keys[at]))
    }

    fn content(&self, at: usize) -> Option<ContentHash> {
        self.count();
        let key = self.keys[at];
        self.keyed.then(|| ContentHash(u128::from(key) << 32 | u128::from(self.edits(key))))
    }

    fn measure_extent(&self, at: usize, key: &ExtentKey) -> Option<MeasuredExtent> {
        self.in_frame.then(|| {
            self.measures.set(self.measures.get() + 1);
            self.measured(self.keys[at], key)
        })
    }
}

fn window() -> RowWindow<u64> {
    RowWindow::new(ListWindow::new(f64::from(VIEW), Overscan::default()))
}

/// Gives a height to the next `most` rows that are asked for, as a worker does.
fn work(window: &mut RowWindow<u64>, rows: &Rows, most: usize) {
    let work = window.take_work(rows, most).unwrap();
    for row in &work.rows {
        window.answer(&work, row, rows.measured(row.key, &work.extent_key));
    }
}

fn frame(window: &mut RowWindow<u64>, rows: &Rows, width: f32, now: f64) -> Arranged<u64> {
    let arranged = window.arrange(rows, wide(width), VIEW, now);
    assert!(window.painted(&arranged));
    arranged
}

/// Frames with a worker between them until every row in view is there.
fn ready(window: &mut RowWindow<u64>, rows: &Rows, width: f32, now: f64) -> Arranged<u64> {
    for _ in 0..50 {
        let arranged = frame(window, rows, width, now);
        if arranged.showing == Showing::Rows {
            return arranged;
        }
        work(window, rows, 20);
    }
    panic!("the rows never came");
}

/// The rows in view with their tops and heights.
fn seen(arranged: &Arranged<u64>, rows: &Rows) -> Vec<(u64, f64, f32)> {
    let place = |&at: &usize| (rows.keys[at], arranged.extents.start(at) - arranged.offset, arranged.extents.extent(at));
    let in_view = |row: &(u64, f64, f32)| row.1 < f64::from(VIEW) && row.1 + f64::from(row.2) > 0.0;
    arranged.rows.iter().map(place).filter(in_view).collect()
}

fn same_places(a: &[(u64, f64, f32)], b: &[(u64, f64, f32)]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.0 == b.0 && a.2 == b.2 && (a.1 - b.1).abs() < 1e-3)
}

#[test]
fn a_frame_stays_for_a_moment_while_rows_are_measured_and_then_placeholders_stand_for_them() {
    let rows = Rows::new(500);
    let mut window = window();
    ready(&mut window, &rows, 300.0, 0.0);
    window.list_mut().scroll_by(5_000.0);
    let before = seen(&ready(&mut window, &rows, 300.0, 1.0), &rows);

    // At another width nothing is known, and the person scrolls.
    window.list_mut().scroll_by(10.0);
    let held = frame(&mut window, &rows, 400.0, LATER);
    assert_eq!(held.showing, Showing::Held);
    assert!(same_places(&seen(&held, &rows), &before));
    assert!(window.is_busy());
    let wake = held.wake.expect("the placeholders come without another event");

    let gaps = frame(&mut window, &rows, 400.0, wake + FRAME);
    assert_eq!(gaps.showing, Showing::Placeholders);
    let (first, last) = (gaps.placeholders.first().unwrap(), gaps.placeholders.last().unwrap());
    assert!(first.top <= 0.0 && last.top + f64::from(last.extent) >= f64::from(VIEW), "the view is covered");
    assert!(gaps.placeholders.windows(2).all(|pair| (pair[0].top + f64::from(pair[0].extent) - pair[1].top).abs() < 1e-3));

    let there = ready(&mut window, &rows, 400.0, wake + 2.0 * FRAME);
    assert!(there.placeholders.is_empty() && !window.is_busy());
    let there = seen(&there, &rows);
    // Rows above it that are measured later move nothing.
    work(&mut window, &rows, rows.len());
    assert!(same_places(&seen(&frame(&mut window, &rows, 400.0, LATER * 2.0), &rows), &there));
}

#[test]
fn a_row_that_is_not_measured_takes_no_press() {
    let rows = Rows::new(500);
    let mut window = window();
    let shown = ready(&mut window, &rows, 400.0, 0.0);
    let hit = |arranged: &Arranged<u64>, y: f32| {
        let layout = craft_behavior::ExtentLayout::of_extents(&arranged.extents, arranged.width, &arranged.rows).unwrap();
        layout.hit(Pos2::new(5.0, y), ScrollPos { x: 0.0, y: arranged.offset })
    };
    assert!(hit(&shown, 250.0).is_some());
    window.list_mut().scroll_by(20_000.0);
    frame(&mut window, &rows, 400.0, LATER);
    let gaps = frame(&mut window, &rows, 400.0, 2.0 * LATER);
    assert_eq!(gaps.showing, Showing::Placeholders);
    assert_eq!(hit(&gaps, 250.0), None);
}

#[test]
fn a_row_that_is_written_anew_grows_in_the_frame_that_can_measure_it() {
    for in_frame in [true, false] {
        let rows = Rows { in_frame, ..Rows::new(50) };
        let mut window = window();
        let before = seen(&ready(&mut window, &rows, 400.0, 0.0), &rows);
        let key = before[1].0;
        *rows.edits.borrow_mut().entry(key).or_default() += 1;
        let after = frame(&mut window, &rows, 400.0, LATER);
        assert_eq!(after.showing, if in_frame { Showing::Rows } else { Showing::Held });
        // Its old height is not shown for its new text by a frame that calls itself complete.
        assert_eq!(same_places(&seen(&after, &rows), &before), !in_frame);
        let after = seen(&ready(&mut window, &rows, 400.0, LATER + FRAME), &rows);
        assert_eq!((after[1].0, after[1].1), (key, before[1].1));
        assert!(after[1].2 > before[1].2);
    }
}

#[test]
fn a_frame_measures_all_rows_in_view_and_no_more_beside_them_than_it_may() {
    let rows = Rows::new(500).in_frame();
    let near = || RowWindow::new(ListWindow::new(f64::from(VIEW), Overscan::new(0.0, 1_000.0)));
    let first = near().budget(0).arrange(&rows, wide(400.0), VIEW, 0.0);
    assert_eq!(first.showing, Showing::Rows);
    let in_view = rows.measures.replace(0);
    assert!(in_view >= seen(&first, &rows).len());

    let mut window = near().budget(2);
    for call in 1..=3 {
        window.arrange(&rows, wide(400.0), VIEW, 0.0);
        assert_eq!(rows.measures.get(), in_view + 2, "after call {call}");
    }
    window.arrange(&rows, wide(400.0), VIEW, FRAME);
    assert_eq!(rows.measures.get(), in_view + 4);
}

/// A view of rows a point high has more of them than a frame has time for. It goes on with them in the next, and asks for it.
#[test]
fn a_view_of_very_many_rows_is_measured_over_some_frames() {
    struct Thin(Cell<usize>);
    impl DisplayOrder<u64> for Thin {
        fn len(&self) -> usize {
            5_000
        }
        fn key(&self, at: usize) -> u64 {
            at as u64
        }
    }
    impl ItemSource<u64> for Thin {
        fn extent(&self, _: usize, _: &ExtentKey) -> RowExtent {
            RowExtent::Pending { guess: 1.0 }
        }
        fn measure_extent(&self, _: usize, _: &ExtentKey) -> Option<MeasuredExtent> {
            self.0.set(self.0.get() + 1);
            Some(1.0.into())
        }
    }
    let (rows, mut window) = (Thin(Cell::new(0)), window());
    let mut frames = 0;
    loop {
        rows.0.set(0);
        let now = LATER * f64::from(frames);
        let arranged = window.arrange(&rows, wide(400.0), VIEW, now);
        window.painted(&arranged);
        assert!(rows.0.get() < 400, "{} measured in a frame", rows.0.get());
        frames += 1;
        if arranged.showing == Showing::Rows {
            break;
        }
        assert_eq!(arranged.wake, Some(now), "the rest comes with the next frame");
    }
    assert!(frames > 1);
}

#[test]
fn a_width_that_comes_back_needs_nothing_measured() {
    let rows = Rows::new(200);
    let mut window = window();
    ready(&mut window, &rows, 400.0, 0.0);
    window.list_mut().scroll_by(300.0);
    let before = seen(&ready(&mut window, &rows, 400.0, LATER), &rows);

    let held = frame(&mut window, &rows, 300.0, 2.0 * LATER);
    assert_eq!((held.showing, held.width), (Showing::Held, 400.0), "the old rows stay at the width they were laid out in");
    assert!(same_places(&seen(&held, &rows), &before));
    let narrow = ready(&mut window, &rows, 300.0, 2.0 * LATER + FRAME);
    assert_eq!(narrow.width, 300.0);

    let back = frame(&mut window, &rows, 400.0, 3.0 * LATER);
    assert_eq!(back.showing, Showing::Rows, "at once");
    assert_eq!(seen(&back, &rows).iter().map(|row| row.2).collect::<Vec<_>>(), before.iter().map(|row| row.2).collect::<Vec<_>>());
}

#[test]
fn an_answer_for_another_width_is_kept_for_that_width_only() {
    let rows = Rows::new(200);
    let mut window = window();
    window.arrange(&rows, wide(400.0), VIEW, 0.0);
    let asked = window.take_work(&rows, 100).unwrap();
    window.arrange(&rows, wide(300.0), VIEW, FRAME);
    let answers: Vec<MeasureResult> = asked.rows.iter().map(|row| window.answer(&asked, row, rows.height(row.key, 400.0))).collect();
    assert!(answers.iter().all(|answer| *answer == MeasureResult::Stale));
    assert_ne!(window.arrange(&rows, wide(300.0), VIEW, 2.0 * FRAME).showing, Showing::Rows);
    assert_eq!(window.arrange(&rows, wide(400.0), VIEW, 3.0 * FRAME).showing, Showing::Rows);
}

/// When a face comes, the rows that wait for one are measured again and the others are not, also those that no memory of
/// heights has. Those that are seen stay as they are until they are out of view.
#[test]
fn a_face_that_comes_measures_only_the_rows_again_that_wait_for_one() {
    let rows = Rows::new(300);
    let mut window = window().memory(MemoryExtentCache::new(1, 1)).budget(0);
    let with = |face: u64| wide(400.0).faces(FacesNow::new(0, 0, face));
    let paint = |window: &mut RowWindow<u64>, face: u64, now: f64| {
        let arranged = window.arrange(&rows, with(face), VIEW, now);
        assert!(window.painted(&arranged));
        arranged
    };
    let all = |window: &mut RowWindow<u64>| {
        let work = window.take_work(&rows, 1_000).unwrap();
        for row in &work.rows {
            assert_eq!(window.answer(&work, row, rows.measured(row.key, &work.extent_key)), MeasureResult::Set);
        }
        work.rows.into_iter().map(|row| row.key).collect::<Vec<u64>>()
    };
    paint(&mut window, 1, 0.0);
    assert_eq!(all(&mut window).len(), 300);
    window.list_mut().reveal(&150, craft_behavior::RevealAlign::Start);
    let before = seen(&paint(&mut window, 1, LATER), &rows);

    let after = paint(&mut window, 9, LATER + FRAME);
    assert_eq!((after.showing, seen(&after, &rows)), (Showing::Rows, before.clone()));
    let is_seen = |key: u64| before.iter().any(|row| row.0 == key);
    assert_eq!(window.earlier_faces(&150), Some(FacesNow::new(0, 0, 1)));
    assert!((0..300).all(|key| window.earlier_faces(&key).is_some() == (waits(key) && is_seen(key))));
    let mut again = all(&mut window);
    again.sort_unstable();
    assert_eq!(again, rows.keys.iter().copied().filter(|key| waits(*key) && !is_seen(*key)).collect::<Vec<_>>());

    // They take the new face once they are gone, for the next time.
    window.list_mut().reveal(&10, craft_behavior::RevealAlign::Start);
    paint(&mut window, 9, 2.0 * LATER);
    paint(&mut window, 9, 2.0 * LATER + FRAME);
    all(&mut window);
    window.list_mut().reveal(&150, craft_behavior::RevealAlign::Start);
    let back = seen(&paint(&mut window, 9, 2.0 * LATER + 2.0 * FRAME), &rows);
    assert_eq!(back[0].0, 150);
    for (key, _, height) in &back {
        assert_eq!(*height, rows.height(*key, 400.0) + if waits(*key) { 9.0 } else { 0.0 });
    }
}

/// Paints with the face `face` at hand, and checks that all that was in view before and is now stayed as it was.
fn still(window: &mut RowWindow<u64>, rows: &Rows, face: u64, now: f64, before: &Arranged<u64>, what: &str) -> Arranged<u64> {
    let after = painted_with(window, rows, face, now);
    assert_eq!(changed_rows(&built(before, rows), &built(&after, rows), 0.0..f64::from(VIEW)), Vec::<u64>::new(), "{what}");
    after
}

fn painted_with(window: &mut RowWindow<u64>, rows: &Rows, face: u64, now: f64) -> Arranged<u64> {
    let arranged = window.arrange(rows, wide(400.0).faces(FacesNow::new(0, 0, face)), VIEW, now);
    assert!(window.painted(&arranged));
    arranged
}

fn built(arranged: &Arranged<u64>, rows: &Rows) -> craft_behavior::BuiltRows<u64> {
    painted_rows(0, seen(arranged, rows))
}

fn shows(arranged: &Arranged<u64>, rows: &Rows, key: u64) -> Option<f32> {
    seen(arranged, rows).iter().find(|row| row.0 == key).map(|row| row.2)
}

/// A row that waits for a face and comes into the view by itself, by a reveal, by a scroll or by the thumb is not seen before
/// it has the face. What was in view stays, and a row that is added at the end is not there until then.
#[test]
fn a_new_row_is_seen_with_the_face_it_waits_for() {
    for way in ["append", "reveal", "scroll", "thumb"] {
        let mut rows = Rows::new(501).in_frame();
        rows.keys.pop();
        let mut window = window();
        window.list_mut().follow_end();
        painted_with(&mut window, &rows, 1, 0.0);
        if way != "append" {
            window.list_mut().reveal(&(if way == "scroll" { 101 } else { 7 }), craft_behavior::RevealAlign::Start);
        }
        let before = painted_with(&mut window, &rows, 1, 0.0);
        rows.loading.set(true);
        let new = match way {
            "append" => {
                rows.keys.push(500);
                500
            }
            "reveal" => {
                window.list_mut().reveal(&300, craft_behavior::RevealAlign::Start);
                300
            }
            "scroll" => {
                window.list_mut().scroll_by(-f64::from(rows.height(100, 400.0)));
                100
            }
            _ => {
                window.press_thumb();
                window.drag_thumb(0.5);
                0
            }
        };
        let first = painted_with(&mut window, &rows, 1, LATER);
        assert_eq!(first.showing, if way == "append" { Showing::Rows } else { Showing::Placeholders }, "{way}");
        assert!(first.wake.is_some_and(|wake| wake <= LATER + 1.1), "{way}");
        let is_new = |row: u64| waits(row) && shows(&before, &rows, row).is_none();
        assert!(!seen(&first, &rows).iter().any(|row| is_new(row.0)), "{way}: {:?}", seen(&first, &rows));
        if way == "append" {
            assert!(same_places(&seen(&first, &rows), &seen(&before, &rows)));
        }
        rows.loading.set(false);
        // One more at the end pushes the others up.
        let there = if way == "append" {
            painted_with(&mut window, &rows, 40, LATER + FRAME)
        } else {
            still(&mut window, &rows, 40, LATER + FRAME, &first, way)
        };
        assert_eq!(there.showing, Showing::Rows, "{way}");
        let new = if way == "thumb" { seen(&there, &rows).iter().map(|row| row.0).find(|key| waits(*key)).unwrap() } else { new };
        assert_eq!(shows(&there, &rows, new), Some(rows.height(new, 400.0) + 40.0), "{way}");
    }
}

/// A row that needs several faces, which come one after the other, is seen once, with all of them, however long each takes
/// while they take a second together at most; also where the worker has to measure it anew for each. After a second it is seen
/// with those that are there, and keeps them.
#[test]
fn a_new_row_waits_for_all_the_faces_it_needs() {
    for (faces, each) in [(2, 0.1), (3, 0.1), (2, 0.15), (3, 0.15), (2, 0.3), (3, 0.3), (3, 0.45)] {
        for is_measured_in_frame in [true, false] {
            let context = format!("{faces} faces, each after {each}, in the frame {is_measured_in_frame}");
            let mut rows = Rows::new(501);
            rows.in_frame = is_measured_in_frame;
            rows.keys.pop();
            let mut window = window();
            window.list_mut().follow_end();
            for at in 0..20 {
                painted_with(&mut window, &rows, 0, f64::from(at) * FRAME);
                work(&mut window, &rows, 100);
            }
            rows.keys.push(500);
            let mut heights: Vec<f32> = Vec::new();
            let mut is_shown = false;
            for at in 0..120 {
                let since = f64::from(at) * FRAME;
                let there = (((since + 1e-6) / each) as u64).min(faces);
                rows.loading.set(there < faces);
                let shown = painted_with(&mut window, &rows, there, LATER + since);
                let now = shows(&shown, &rows, 500).filter(|_| shown.placeholders.iter().all(|row| row.at != 500) && shown.showing != Showing::Held);
                assert!(!is_shown || now.is_some(), "{context}: it is gone again after {since}");
                is_shown = now.is_some();
                heights.extend(now);
                if !is_shown {
                    assert!(since < 1.1 && since < faces as f64 * each + 0.1, "{context}: nothing after {since}");
                }
                work(&mut window, &rows, 100);
            }
            heights.dedup();
            let with = if faces as f64 * each <= 1.0 { faces } else { (1.0 / each) as u64 };
            assert_eq!(heights, [rows.height(500, 400.0) + with as f32], "{context}");
        }
    }
}

/// A face that does not come is not waited for longer than a moment. The row then keeps the look it was given, whatever comes
/// later and however often, until it is out of the view.
#[test]
fn a_row_that_was_seen_without_its_face_keeps_that_look() {
    let mut rows = Rows::new(501).in_frame();
    rows.keys.pop();
    let mut window = window();
    window.list_mut().follow_end();
    painted_with(&mut window, &rows, 1, 0.0);
    rows.loading.set(true);
    rows.keys.push(500);
    let mut shown = painted_with(&mut window, &rows, 1, LATER);
    for at in 1..90 {
        shown = painted_with(&mut window, &rows, 1, LATER + f64::from(at) * FRAME);
        let waited = f64::from(at) * FRAME;
        assert_eq!((shown.showing, shows(&shown, &rows, 500).is_some()), (Showing::Rows, waited >= 1.0), "after {waited}");
    }
    let old = rows.height(500, 400.0) + 1.0;
    for face in 2..5 {
        shown = still(&mut window, &rows, face, 2.0 * LATER + f64::from(face as u32), &shown, "a late face");
        assert_eq!((shown.showing, shows(&shown, &rows, 500)), (Showing::Rows, Some(old)));
        assert_eq!(window.earlier_faces(&500), Some(FacesNow::new(0, 0, 1)));
    }
    // A row that comes while it is there, as in a stream.
    rows.loading.set(false);
    rows.keys.push(501);
    shown = painted_with(&mut window, &rows, 4, 3.0 * LATER);
    assert_eq!(shows(&shown, &rows, 500), Some(old));
    window.list_mut().reveal(&5, craft_behavior::RevealAlign::Start);
    for at in 0..3 {
        painted_with(&mut window, &rows, 4, 4.0 * LATER + f64::from(at) * FRAME);
    }
    assert_eq!(window.earlier_faces(&500), None);
    window.list_mut().reveal(&500, craft_behavior::RevealAlign::End);
    let back = painted_with(&mut window, &rows, 4, 5.0 * LATER);
    assert_eq!(shows(&back, &rows, 500), Some(rows.height(500, 400.0) + 4.0));
}

/// Where no face is on its way, a row with a character that none has does not wait for one.
#[test]
fn nothing_waits_for_a_face_that_is_not_on_its_way() {
    let mut rows = Rows::new(40).in_frame();
    let mut window = window();
    window.list_mut().follow_end();
    assert_eq!(painted_with(&mut window, &rows, 1, 0.0).showing, Showing::Rows);
    rows.keys.push(500);
    let shown = painted_with(&mut window, &rows, 1, FRAME);
    assert!(waits(500) && shows(&shown, &rows, 500).is_some());
}

/// Rows that a worker measured, and that waited for a face, are given out again when it is there, also where the worker asked
/// for more while they waited.
#[test]
fn rows_that_waited_for_a_face_are_given_out_again() {
    let rows = Rows::new(40);
    let mut window = window();
    rows.loading.set(true);
    for at in 0..6 {
        let shown = painted_with(&mut window, &rows, 1, f64::from(at) * FRAME);
        assert_ne!(shown.showing, Showing::Rows);
        work(&mut window, &rows, 100);
    }
    rows.loading.set(false);
    for at in 6..8 {
        painted_with(&mut window, &rows, 2, f64::from(at) * FRAME);
        work(&mut window, &rows, 100);
    }
    let shown = painted_with(&mut window, &rows, 2, 9.0 * FRAME);
    assert_eq!((shown.showing, shows(&shown, &rows, 0)), (Showing::Rows, Some(rows.height(0, 400.0) + 2.0)));
}

/// A row in view that shows something else is laid out with the faces of that frame, and does not change again when one comes.
#[test]
fn a_row_that_is_written_in_view_grows_once() {
    let rows = Rows::new(500).in_frame();
    let mut window = window();
    painted_with(&mut window, &rows, 1, 0.0);
    window.list_mut().reveal(&99, craft_behavior::RevealAlign::Start);
    painted_with(&mut window, &rows, 1, 0.0);
    painted_with(&mut window, &rows, 2, FRAME);
    assert_eq!(window.earlier_faces(&100), Some(FacesNow::new(0, 0, 1)));
    rows.loading.set(true);
    rows.write(100);
    let written = painted_with(&mut window, &rows, 2, LATER);
    let height = rows.height(100, 400.0) + 2.0;
    assert_eq!((written.showing, shows(&written, &rows, 100)), (Showing::Rows, Some(height)));
    let after = still(&mut window, &rows, 3, LATER + FRAME, &written, "a late face");
    assert_eq!(shows(&after, &rows, 100), Some(height));
}

/// A row in view that is written again and then needs a face stays as it was painted until the face is there, however often it
/// is written meanwhile, and then changes once to what was written and the face. It waits for a second at most, and not again.
#[test]
fn a_row_that_is_written_in_another_script_changes_once() {
    // The frames until the face is there, and how often the row is written from one frame to the next.
    for (comes, writes) in [(1, 1), (6, 1), (6, 6), (50, 1), (50, 40), (200, 1), (200, 150)] {
        for has_earlier in [false, true] {
            let context = format!("the face comes after {comes} frames, {writes} writes, an earlier look {has_earlier}");
            let mut rows = Rows::new(500).in_frame();
            rows.paints_earlier = true;
            let mut window = window();
            painted_with(&mut window, &rows, 1, 0.0);
            window.list_mut().reveal(&99, craft_behavior::RevealAlign::Start);
            let mut shown = painted_with(&mut window, &rows, 1, 0.0);
            let before = if has_earlier { 2 } else { 1 };
            shown = still(&mut window, &rows, before, FRAME, &shown, &context);
            assert_eq!(window.earlier_faces(&100).is_some(), has_earlier);
            let old = shows(&shown, &rows, 100).unwrap();
            let face_in = |frame: i32| if frame >= comes { before + 1 } else { before };
            // A second of frames.
            let waits_for = comes.min(60);
            for at in 0..260 {
                if at < writes {
                    rows.write(100);
                }
                rows.loading.set(at < comes);
                shown = painted_with(&mut window, &rows, face_in(at), LATER + f64::from(at) * FRAME);
                assert_eq!((shown.showing, window.shows_earlier(&100)), (Showing::Rows, at < waits_for), "{context}, frame {at}");
                // It has the faces of when it was laid out last.
                let laid_out = waits_for.max(at.min(writes - 1));
                let new = rows.height(100, 400.0) + face_in(laid_out) as f32;
                assert_eq!(shows(&shown, &rows, 100), Some(if at < waits_for { old } else { new }), "{context}, frame {at}");
                assert!(at >= waits_for || shown.wake.is_some_and(|wake| wake <= LATER + 1.0), "{context}: nothing ends the wait");
            }
        }
    }
}

/// Whatever the person and the source do while faces come at any time: a frame in which neither did a thing leaves all that
/// is in view as it was, unless a row that was added comes now as its wait is over. Then those around it make room, and none
/// gets another height.
#[test]
fn nothing_in_view_moves_by_a_face_at_any_time() {
    let mut come = 0;
    for seed in 1..=200_u64 {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut random = |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as usize
        };
        let mut rows = Rows::new(150 + random(2_000) as u64);
        rows.in_frame = random(4) > 0;
        let mut window = window().budget(random(5));
        if random(2) == 0 {
            window.list_mut().follow_end();
        }
        let (mut now, mut face, mut next) = (0.0, 1, 1_000_000);
        let mut shown = painted_with(&mut window, &rows, face, now);
        for step in 0..120 {
            now += if random(10) == 0 { 0.3 } else { FRAME };
            let mut happened = true;
            let at = random(rows.keys.len());
            match random(14) {
                0 => {
                    rows.keys.push(next);
                    next += 1;
                }
                1 => rows.keys.insert(at, next + 5_000_000 + step),
                2 => rows.write(rows.keys[at]),
                3 => rows.write(seen(&shown, &rows).get(1).map_or(0, |row| row.0)),
                4 => window.list_mut().scroll_by(random(2_000) as f64 - 1_000.0),
                5 => drop(window.list_mut().reveal(&rows.keys[at], craft_behavior::RevealAlign::Center)),
                _ => happened = false,
            }
            if random(3) == 0 {
                face += 1;
            }
            rows.loading.set(random(3) == 0);
            work(&mut window, &rows, random(20));
            let was_whole = shown.showing == Showing::Rows;
            let before = shown;
            shown = if happened || !was_whole {
                painted_with(&mut window, &rows, face, now)
            } else {
                let after = painted_with(&mut window, &rows, face, now);
                let came = (0..rows.keys.len()).filter(|at| before.extents.extent(*at) == 0.0 && after.extents.extent(*at) > 0.0).count();
                let (was, is) = (built(&before, &rows), built(&after, &rows));
                let changed = changed_rows(&was, &is, 0.0..f64::from(VIEW));
                assert!(came > 0 || changed.is_empty(), "seed {seed}, step {step}: {changed:?} moved");
                let (was, is) = (seen(&before, &rows), seen(&after, &rows));
                let same_height = |row: &(u64, f64, f32)| is.iter().all(|now| now.0 != row.0 || now.2 == row.2);
                assert!(was.iter().all(same_height), "seed {seed}, step {step}: {was:?} {is:?}");
                come += came;
                assert_eq!(after.showing, Showing::Rows, "seed {seed}, step {step}: a face takes nothing from the view");
                after
            };
            let there = seen(&shown, &rows);
            assert!(there.windows(2).all(|pair| (pair[0].1 + f64::from(pair[0].2) - pair[1].1).abs() < 1e-3 || shown.showing != Showing::Rows));
        }
        // Nothing waits for ever, and a view that is new has the faces.
        rows.loading.set(false);
        rows.in_frame = true;
        window.list_mut().reveal(&rows.keys[rows.keys.len() / 2], craft_behavior::RevealAlign::Start);
        for at in 0..3 {
            shown = painted_with(&mut window, &rows, face, now + LATER * f64::from(at + 1));
        }
        assert_eq!(shown.showing, Showing::Rows, "seed {seed}");
        assert!((0..rows.keys.len()).all(|at| shown.extents.extent(at) > 0.0), "seed {seed}: a row is still not there");
    }
    assert!(come > 0);
}

/// Of two rows that are added at the end the later one does not show before the earlier one, which waits, also in the time in
/// which the worker has to measure the earlier one again, as another face came for it.
#[test]
fn a_row_does_not_overtake_one_that_waits_to_be_measured_again() {
    let mut rows = Rows::new(500).in_frame();
    let mut window = window();
    window.list_mut().follow_end();
    painted_with(&mut window, &rows, 1, 0.0);
    rows.in_frame = false;
    rows.loading.set(true);
    rows.keys.extend([500, 501]);
    let last = |shown: &Arranged<u64>, rows: &Rows| seen(shown, rows).last().map(|row| row.0);
    for at in 0..6 {
        let shown = painted_with(&mut window, &rows, 1, LATER + f64::from(at) * FRAME);
        assert_eq!(last(&shown, &rows), Some(499), "frame {at}");
        work(&mut window, &rows, 100);
    }
    let shown = painted_with(&mut window, &rows, 2, LATER + 6.0 * FRAME);
    assert_eq!((shown.showing, last(&shown, &rows)), (Showing::Rows, Some(499)), "one face came, and another is to come");
    rows.loading.set(false);
    work(&mut window, &rows, 100);
    let shown = painted_with(&mut window, &rows, 2, LATER + 7.0 * FRAME);
    assert_eq!(last(&shown, &rows), Some(501));
    assert_eq!(shows(&shown, &rows, 500), Some(rows.height(500, 400.0) + 2.0));
}

/// A row that is revealed while it waits for a face lands where it was to, however near the view it was, unless the person goes
/// elsewhere first.
#[test]
fn a_row_that_is_revealed_and_waits_lands_where_it_was_to() {
    use craft_behavior::RevealAlign::{Center, End, Nearest, Start};
    for (from, to) in [(101, 100), (102, 100), (104, 100), (300, 100), (90, 100)] {
        for align in [Start, Center, End, Nearest] {
            for scrolls in [false, true] {
                let context = format!("from {from} to {to}, {align:?}, scrolls: {scrolls}");
                let rows = Rows::new(500).in_frame();
                let mut window = window();
                painted_with(&mut window, &rows, 1, 0.0);
                window.list_mut().reveal(&from, Start);
                painted_with(&mut window, &rows, 1, 1.0);
                rows.loading.set(true);
                window.list_mut().reveal(&to, align);
                for at in 0..12 {
                    let shown = painted_with(&mut window, &rows, 1, LATER + f64::from(at) * FRAME);
                    assert_eq!(shows(&shown, &rows, to), None, "{context}: it waits");
                }
                if scrolls {
                    window.list_mut().scroll_by(3.0);
                }
                let before = painted_with(&mut window, &rows, 1, LATER + 12.0 * FRAME);
                rows.loading.set(false);
                let shown = painted_with(&mut window, &rows, 2, LATER + 13.0 * FRAME);
                if scrolls {
                    let stays = |row: &(u64, f64, f32)| seen(&shown, &rows).contains(row);
                    let (was, now) = (seen(&before, &rows), seen(&shown, &rows));
                    assert!(was.is_empty() || was.iter().any(stays), "{context}: what the person scrolled to stays, from {was:?} to {now:?}");
                    continue;
                }
                let row = seen(&shown, &rows).into_iter().find(|row| row.0 == to);
                let (_, top, height) = row.unwrap_or_else(|| panic!("{context}: it is not in view"));
                let room = f64::from(VIEW - height);
                let expected = match align {
                    Start => 0.0,
                    Center => room / 2.0,
                    End => room,
                    _ if from > to => 0.0,
                    _ => top.clamp(0.0, room),
                };
                assert!((top - expected).abs() < 0.1, "{context}: {height} high at {top}, not at {expected}");
                // It stays there.
                assert_eq!(seen(&painted_with(&mut window, &rows, 2, LATER + 14.0 * FRAME), &rows), seen(&shown, &rows), "{context}");
            }
        }
    }
}

/// A row above those in view that is revealed while it waits for a face takes none of them from the view: it comes above them
/// when it is ready.
#[test]
fn a_row_that_is_revealed_and_waits_takes_nothing_from_the_view() {
    let rows = Rows::new(500).in_frame();
    let mut window = window();
    painted_with(&mut window, &rows, 1, 0.0);
    window.list_mut().reveal(&101, craft_behavior::RevealAlign::Start);
    let before = painted_with(&mut window, &rows, 1, 0.0);
    rows.loading.set(true);
    window.list_mut().reveal(&100, craft_behavior::RevealAlign::Start);
    for at in 0..6 {
        let shown = painted_with(&mut window, &rows, 1, LATER + f64::from(at) * FRAME);
        assert!(shows(&shown, &rows, 100).is_none(), "frame {at}: it waits");
        assert!(seen(&before, &rows)[..2].iter().all(|row| shows(&shown, &rows, row.0) == Some(row.2)), "frame {at}: {:?}", seen(&shown, &rows));
    }
    rows.loading.set(false);
    let shown = painted_with(&mut window, &rows, 9, LATER + 6.0 * FRAME);
    let now = seen(&shown, &rows);
    assert_eq!((now[0].0, now[0].1), (100, 0.0), "it comes above them, where it was to go");
    assert_eq!((now[1].0, now[1].2), (101, seen(&before, &rows)[0].2));
}

/// Rows in the view are written, the person scrolls and more rows come while one at the end waits for its face: all of that
/// shows at once, and the one that waits comes as it is ready.
#[test]
fn a_row_that_waits_at_the_end_keeps_nothing_else_from_going_on() {
    for in_frame in [true, false] {
        let mut rows = Rows::new(504).in_frame();
        rows.keys.truncate(500);
        let mut window = window();
        window.list_mut().follow_end();
        painted_with(&mut window, &rows, 1, 0.0);
        rows.in_frame = in_frame;
        rows.loading.set(true);
        rows.keys.push(500);
        let mut height = rows.height(499, 400.0);
        for at in 0..40 {
            let now = LATER + f64::from(at) * FRAME;
            if at % 4 == 0 {
                rows.write(499);
            }
            if at == 20 {
                // It comes after the one that waits, and does not overtake it.
                rows.keys.push(501);
            }
            let mut shown = painted_with(&mut window, &rows, 1, now);
            // The worker is as fast as the frames. Rows above come into the view too.
            for _ in 0..if in_frame { 0 } else { 2 } {
                work(&mut window, &rows, 100);
                shown = painted_with(&mut window, &rows, 1, now);
            }
            let there = seen(&shown, &rows);
            let last = there.last().unwrap();
            assert_eq!((shown.showing, last.0), (Showing::Rows, 499), "in the frame {in_frame}, frame {at}");
            assert!((last.1 + f64::from(last.2) - f64::from(VIEW)).abs() < 1e-3 && window.list().follows_end(), "the end is that row's");
            assert!(at % 4 != 0 || last.2 > height, "it goes on growing");
            height = last.2;
        }
        let top = |shown: &Arranged<u64>, rows: &Rows| seen(shown, rows).iter().find(|row| row.0 == 499).map(|row| row.1).unwrap();
        let before = painted_with(&mut window, &rows, 1, LATER + 40.0 * FRAME);
        window.list_mut().scroll_by(-30.0);
        let scrolled = painted_with(&mut window, &rows, 1, LATER + 41.0 * FRAME);
        assert!((top(&scrolled, &rows) - top(&before, &rows) - 30.0).abs() < 1e-3);
        window.list_mut().follow_end();
        rows.loading.set(false);
        rows.in_frame = true;
        let there = painted_with(&mut window, &rows, 9, LATER + 42.0 * FRAME);
        assert_eq!(shows(&there, &rows, 500), Some(rows.height(500, 400.0) + 9.0));
        assert!(shows(&there, &rows, 501).is_some() && there.showing == Showing::Rows);
    }
}

/// Each row waits a second from when it first did, however long others waited before it, and no row waits again for a face
/// that did not come in that time. Another face is waited for.
#[test]
fn a_face_that_does_not_come_is_waited_for_once() {
    let mut rows = Rows::new(501).in_frame();
    rows.keys.pop();
    let mut window = window();
    window.list_mut().follow_end();
    painted_with(&mut window, &rows, 1, 0.0);
    rows.loading.set(true);
    let mut waited = |rows: &mut Rows, new: u64, since: f64| {
        rows.keys.push(new);
        (0..120).find(|at| {
            let shown = painted_with(&mut window, rows, 1, since + f64::from(*at) * FRAME);
            assert_eq!(shown.showing, Showing::Rows);
            shows(&shown, rows, new).is_some()
        })
    };
    assert!(waited(&mut rows, 505, LATER).is_some_and(|frames| (50..=61).contains(&frames)));
    assert_eq!(waited(&mut rows, 510, 2.0 * LATER), Some(0));
    rows.loading_other.set(true);
    assert!(waited(&mut rows, 525, 3.0 * LATER).is_some_and(|frames| (50..=61).contains(&frames)), "it lacks another one too");
    assert_eq!(waited(&mut rows, 560, 4.0 * LATER), Some(0));
    // Nor does one in view that is written again.
    rows.paints_earlier = true;
    rows.write(560);
    painted_with(&mut window, &rows, 1, 5.0 * LATER);
    assert!(!window.shows_earlier(&560));
}

/// What a row waited for, or how it was painted, counts while it is in view only: one that comes back later waits anew, and
/// shows nothing of before.
#[test]
fn a_row_that_left_the_view_waits_anew_when_it_comes_back() {
    let mut rows = Rows::new(500).in_frame();
    rows.paints_earlier = true;
    let mut window = window();
    let mut shown_at = |key: u64, now: f64| {
        window.list_mut().reveal(&key, craft_behavior::RevealAlign::Start);
        let shown = painted_with(&mut window, &rows, 1, now);
        (shown.showing, shows(&shown, &rows, 100).is_some(), window.shows_earlier(&100))
    };
    rows.loading.set(true);
    for at in [0.0, 0.3, 0.6] {
        assert_eq!(shown_at(100, at), (Showing::Placeholders, false, false));
    }
    shown_at(6, 0.7);
    for at in [0.0, 0.3, 0.6] {
        assert_eq!(shown_at(100, LATER + at), (Showing::Placeholders, false, false));
    }
    rows.loading.set(false);
    assert_eq!(shown_at(100, LATER + 0.7), (Showing::Rows, true, false));
    rows.loading.set(true);
    rows.write(100);
    assert_eq!(shown_at(100, LATER + 0.8), (Showing::Rows, true, true));
    shown_at(6, LATER + 0.9);
    assert_eq!(shown_at(100, LATER + 1.0), (Showing::Placeholders, false, false));
}

/// A list that is opened among rows that wait for a face has all of them within a second: they wait side by side, and not one
/// after the other.
#[test]
fn the_rows_of_a_list_that_opens_wait_side_by_side() {
    let rows = Rows::new(500).in_frame();
    rows.loading.set(true);
    let mut window = window();
    for at in 0..60 {
        let shown = painted_with(&mut window, &rows, 1, f64::from(at) * FRAME);
        assert_eq!(shown.showing, Showing::Placeholders);
        assert!(!seen(&shown, &rows).iter().any(|row| waits(row.0)));
    }
    let last = painted_with(&mut window, &rows, 1, 1.0);
    assert_eq!(last.showing, Showing::Rows);
    assert!(seen(&last, &rows).iter().filter(|row| waits(row.0)).count() > 1);
}

/// The person opens a row whose new text, or a row that comes after it, needs a face: its room is there at once, with a
/// placeholder in what is new, and then the text.
#[test]
fn what_the_person_opens_has_its_room_while_it_waits_for_a_face() {
    for comes_after in [false, true] {
        let mut rows = Rows::new(500).in_frame();
        rows.paints_earlier = true;
        let mut window = window();
        window.list_mut().follow_end();
        painted_with(&mut window, &rows, 1, 0.0);
        window.list_mut().reveal(&199, craft_behavior::RevealAlign::Start);
        let before = painted_with(&mut window, &rows, 1, LATER);
        let (key, top, height) = *seen(&before, &rows).iter().find(|row| row.0 == 200).unwrap();
        window.act_on(&key, LATER);
        rows.loading.set(true);
        if comes_after {
            rows.keys.insert(201, 100_000);
        } else {
            rows.write(key);
        }
        for at in 1..54 {
            let now = LATER + f64::from(at) * FRAME;
            let shown = painted_with(&mut window, &rows, 1, now);
            let there = seen(&shown, &rows);
            let row = there.iter().find(|row| row.0 == key).unwrap();
            assert_eq!((shown.showing, row.1), (Showing::Rows, top), "after it {comes_after}");
            let [opened] = shown.opened[..] else { panic!("{:?}", shown.opened) };
            assert!((opened.top - top - f64::from(height)).abs() < 1e-3 && opened.extent > 0.0);
            let next = shown.extents.start(if comes_after { 202 } else { 201 }) - shown.offset;
            assert!((opened.top + f64::from(opened.extent) - next).abs() < 1e-3, "the rows after it have made room");
            assert!(shown.wake.is_some_and(|wake| wake <= LATER + 1.1));
            assert!(shows(&shown, &rows, 100_000).is_none());
        }
        rows.loading.set(false);
        let there = painted_with(&mut window, &rows, 2, LATER + 54.0 * FRAME);
        let written = if comes_after { 100_000 } else { key };
        assert_eq!(shows(&there, &rows, written), Some(rows.height(written, 400.0) + 2.0));
        assert!(there.opened.is_empty() && seen(&there, &rows).iter().any(|row| (row.0, row.1) == (key, top)));
    }
}

/// The person closes a row whose shorter text waits for a face, until long after the press: nothing of it is seen to change
/// before, and then it closes under the pointer, though another row covers more of the view.
#[test]
fn what_the_person_closes_stays_in_place_however_long_its_face_takes() {
    let mut rows = Rows::new(500).in_frame();
    rows.paints_earlier = true;
    rows.write(200);
    (0..9).for_each(|_| rows.write(201));
    let mut window = window();
    painted_with(&mut window, &rows, 1, 0.0);
    window.list_mut().reveal(&199, craft_behavior::RevealAlign::Start);
    let before = painted_with(&mut window, &rows, 1, LATER);
    let (_, top, height) = *seen(&before, &rows).iter().find(|row| row.0 == 200).unwrap();
    window.act_on(&200, LATER);
    rows.loading.set(true);
    for at in 1..110 {
        if at == 54 {
            rows.edits.borrow_mut().remove(&200);
        }
        rows.loading.set(at < 108);
        let shown = painted_with(&mut window, &rows, 1, LATER + f64::from(at) * FRAME);
        let row = *seen(&shown, &rows).iter().find(|row| row.0 == 200).unwrap();
        assert_eq!((row.1, row.2 < height), (top, at >= 108), "frame {at}");
    }
}

/// What the person does with a row ends following only where that changes it or brings rows after it, soon. With the last row
/// that is so where it gets higher, as by "Show more", and not where rows come after it.
#[test]
fn a_row_that_is_acted_on_ends_following_by_what_comes_of_it() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Then {
        Nothing,
        Changes,
        Opens,
        /// Rows come after the last one, and another one in the view changes.
        Streams,
        /// The next row gets another key, as what the server calls it.
        NextIsReplaced,
        NextGoes,
    }
    // The row from the end, what happens, after which time, and whether the list follows its end still.
    let cases = [
        (2, Then::Nothing, 0.1, true),
        (2, Then::Streams, 0.1, true),
        (2, Then::Changes, 0.1, false),
        (2, Then::Opens, 0.1, false),
        (2, Then::Changes, 1.5, true),
        (2, Then::Opens, 600.0, true),
        (2, Then::NextIsReplaced, 0.1, false),
        (1, Then::NextIsReplaced, 0.1, true),
        (1, Then::NextGoes, 0.1, true),
        (0, Then::Streams, 0.1, true),
        (0, Then::Changes, 0.1, false),
        (0, Then::Changes, 1.5, true),
        (0, Then::Opens, 0.1, true),
    ];
    for (from_end, then, after, follows) in cases {
        let context = format!("row {from_end} from the end, {then:?} after {after}");
        let mut rows = Rows::new(500).in_frame();
        let mut window = window();
        window.list_mut().follow_end();
        let before = painted_with(&mut window, &rows, 1, 0.0);
        let at = 499 - from_end;
        let top = seen(&before, &rows).iter().find(|row| row.0 == at as u64).unwrap().1;
        window.act_on(&(at as u64), 0.0);
        match then {
            Then::Nothing => {}
            Then::Changes => rows.write(at as u64),
            Then::Opens => rows.keys.insert(at + 1, 100_001),
            Then::NextIsReplaced => rows.keys[at + 1] = 100_001,
            Then::NextGoes => _ = rows.keys.remove(at + 1),
            Then::Streams => {
                rows.keys.push(100_001);
                rows.write(498);
            }
        }
        // An idle list is painted once, when something comes.
        let shown = painted_with(&mut window, &rows, 1, after);
        assert_eq!(window.list().follows_end(), follows, "{context}");
        if !follows {
            let now = seen(&shown, &rows).iter().find(|row| row.0 == at as u64).map(|row| row.1);
            assert!(now.is_some_and(|now| (now - top).abs() < 1e-3), "{context}: from {top} to {now:?}");
        }
        // And an answer that goes on is followed, where the list follows.
        rows.keys.push(100_002);
        painted_with(&mut window, &rows, 1, after + FRAME);
        assert_eq!((window.list().follows_end(), window.list().at_end()), (follows, follows), "{context}");
    }
}

/// A list that stopped following its end for what the person opened follows it again once that is closed, if nothing is left
/// below the view then. Where less is closed, or rows came meanwhile, the person is not at the end and stays.
#[test]
fn what_is_opened_at_the_end_and_closed_again_leaves_the_list_following() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Then {
        Closes,
        ClosesPartly,
        ClosesAfterOthersCame,
    }
    for (then, is_held) in [Then::Closes, Then::ClosesPartly, Then::ClosesAfterOthersCame].into_iter().flat_map(|then| [(then, false), (then, true)])
    {
        let context = format!("{then:?}, held by the app: {is_held}");
        let mut rows = Rows::new(500).in_frame();
        let mut window = window();
        window.list_mut().follow_end();
        let last = 499;
        painted_with(&mut window, &rows, 1, 0.0);
        let press = |window: &mut RowWindow<u64>, now: f64| {
            window.act_on(&last, now);
            if is_held {
                window.list_mut().hold(&last);
            }
        };
        press(&mut window, 0.0);
        (0..2).for_each(|_| rows.write(last));
        painted_with(&mut window, &rows, 1, FRAME);
        painted_with(&mut window, &rows, 1, 5.0);
        assert!(!window.list().follows_end() && !window.list().at_end(), "{context}");
        if then == Then::ClosesAfterOthersCame {
            rows.keys.extend(1_000..1_010);
            painted_with(&mut window, &rows, 1, 6.0);
        }
        press(&mut window, 9.0);
        rows.edits.borrow_mut().insert(last, u32::from(then == Then::ClosesPartly));
        painted_with(&mut window, &rows, 1, 9.0 + FRAME);
        painted_with(&mut window, &rows, 1, 9.0 + 2.0 * FRAME);
        // What comes next is followed, or not.
        rows.keys.push(2_000);
        painted_with(&mut window, &rows, 1, 12.0);
        let follows = then == Then::Closes;
        assert_eq!((window.list().follows_end(), window.list().at_end()), (follows, follows), "{context}");
    }
}

/// What the person opens and closes is not taken for an answer that is being written: opened again right after, it stays in place.
#[test]
fn what_is_opened_again_soon_stays_in_place_too() {
    let rows = Rows::new(500).in_frame();
    let mut window = window();
    window.list_mut().follow_end();
    let mut before = painted_with(&mut window, &rows, 1, 0.0);
    for (time, is_open) in [(0.0, true), (0.4, false), (0.8, true), (1.2, false), (1.6, true)] {
        window.act_on(&499, time);
        rows.edits.borrow_mut().insert(499, u32::from(is_open));
        let shown = painted_with(&mut window, &rows, 1, time + FRAME);
        let top = |arranged: &Arranged<u64>| seen(arranged, &rows).iter().find(|row| row.0 == 499).map(|row| row.1);
        assert!(!is_open || (!window.list().follows_end() && top(&shown) == top(&before)), "at {time}");
        before = painted_with(&mut window, &rows, 1, time + 2.0 * FRAME);
        assert!(is_open || window.list().follows_end(), "closed at {time}");
    }
}

/// Once the person scrolled up from what they opened, the list follows its end again only as they go there: not as the end comes
/// into view by a taller view, by a state line that goes away, or as what was opened is closed.
#[test]
fn a_list_that_was_scrolled_up_follows_its_end_by_the_person_only() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Then {
        TallerView,
        LastRowsGo,
        Closes,
    }
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Way {
        Wheel,
        Thumb,
        /// The app shows a row for them.
        Reveal,
    }
    for then in [Then::TallerView, Then::LastRowsGo, Then::Closes] {
        for way in [Way::Wheel, Way::Thumb, Way::Reveal] {
            let context = format!("{then:?}, by {way:?}");
            let mut rows = Rows::new(100).in_frame();
            rows.write(97);
            let mut window = window();
            window.list_mut().follow_end();
            painted_with(&mut window, &rows, 1, 0.0);
            window.act_on(&97, 0.0);
            rows.write(97);
            painted_with(&mut window, &rows, 1, FRAME);
            let shown = painted_with(&mut window, &rows, 1, 5.0);
            assert!(!window.list().follows_end() && !window.list().at_end(), "{context}");
            match way {
                Way::Wheel => window.list_mut().scroll_by(-2.0),
                Way::Thumb => {
                    window.press_thumb();
                    window.drag_thumb(-0.0001);
                    window.release_thumb(false);
                }
                Way::Reveal => assert!(window.list_mut().reveal(&seen(&shown, &rows)[0].0, craft_behavior::RevealAlign::Start)),
            }
            painted_with(&mut window, &rows, 1, 6.0);
            let mut view = VIEW;
            match then {
                Then::TallerView => view += 400.0,
                Then::LastRowsGo => rows.keys.truncate(98),
                Then::Closes => _ = rows.edits.borrow_mut().remove(&97),
            }
            for now in [7.0, 7.1] {
                let shown = window.arrange(&rows, wide(400.0).faces(FacesNow::new(0, 0, 1)), view, now);
                assert!(window.painted(&shown));
            }
            assert!(window.list().at_end() && !window.list().follows_end(), "{context}");
        }
    }
}

/// What the app holds as the person closes it stays where it is for that time, and then the list follows its end again, though
/// more came there since: once, or without an end. Not where the row is opened again meanwhile, or the person scrolled.
#[test]
fn what_is_held_as_it_closes_leaves_the_list_following_what_came_since() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Then {
        RowComes(f64),
        LastGrows(f64),
        Streams,
        OpensAgain,
        OpensGroupAgain,
        ScrollsUp,
        ScrollsDown,
    }
    let times = [0.02, 0.1, 0.5, 0.9];
    let goes_on = times.into_iter().flat_map(|after| [Then::RowComes(after), Then::LastGrows(after)]);
    let others = [Then::Streams, Then::OpensAgain, Then::OpensGroupAgain, Then::ScrollsUp, Then::ScrollsDown];
    for then in goes_on.chain(others) {
        // The source says which row is live, or the window has to guess.
        for is_said in [false, true] {
            let context = format!("{then:?}, live rows are said: {is_said}");
            let mut rows = Rows::new(500).in_frame();
            rows.live = is_said.then(|| vec![499]);
            let mut window = window();
            window.list_mut().follow_end();
            painted_with(&mut window, &rows, 1, 0.0);
            for (written, now) in [(3, 1.0), (0, 9.0)] {
                window.list_mut().hold(&498);
                window.act_on(&498, now);
                rows.edits.borrow_mut().insert(498, written);
                painted_with(&mut window, &rows, 1, now + FRAME);
                assert_eq!(window.list().at_end(), written == 0, "{context}");
            }
            let top = |shown: &Arranged<u64>, rows: &Rows| seen(shown, rows).iter().find(|row| row.0 == 498).map(|row| row.1);
            let was = top(&painted_with(&mut window, &rows, 1, 9.0 + 2.0 * FRAME), &rows);
            let mut next = 1_001;
            for frame in 3..180 {
                let (after, is_new) = (f64::from(frame) * FRAME, |at: f64| f64::from(frame - 1) * FRAME < at && at <= f64::from(frame) * FRAME);
                match then {
                    Then::RowComes(at) if is_new(at.max(0.04)) => rows.keys.push(next),
                    Then::LastGrows(at) if is_new(at.max(0.04)) => rows.write(499),
                    Then::Streams if frame % 40 == 0 => {
                        rows.keys.push(next);
                        next += 1;
                    }
                    Then::Streams if frame % 4 == 0 => rows.write(499),
                    Then::OpensAgain if frame == 20 => rows.write(498),
                    Then::OpensGroupAgain if frame == 20 => {
                        rows.live = is_said.then(Vec::new);
                        painted_with(&mut window, &rows, 1, 9.0 + after);
                        rows.keys.insert(499, next);
                    }
                    Then::ScrollsUp if frame == 20 => window.list_mut().scroll_by(-5.0),
                    Then::ScrollsDown if frame == 20 => {
                        rows.write(499);
                        painted_with(&mut window, &rows, 1, 9.0 + after);
                        window.list_mut().scroll_by(5.0);
                    }
                    _ => {}
                }
                let shown = painted_with(&mut window, &rows, 1, 9.0 + after);
                if after < 0.95 && !matches!(then, Then::ScrollsUp | Then::ScrollsDown) {
                    assert_eq!(top(&shown, &rows), was, "{context}, frame {frame}: it is held");
                }
                if matches!(then, Then::RowComes(_) | Then::LastGrows(_)) && !window.list().at_end() {
                    assert!(shown.wake.is_some_and(|wake| wake < 10.2), "{context}: an idle list goes on by itself");
                }
            }
            let follows = matches!(then, Then::RowComes(_) | Then::LastGrows(_) | Then::Streams);
            assert_eq!(window.list().follows_end(), follows, "{context}");
            assert!(!follows || window.list().at_end(), "{context}");
        }
    }
}

/// A press that opens nothing, as on "Copy", beside an answer that is being written or on it, does not keep the list from
/// following, however long the answer takes: nor does what ends it, which is a lasting key for it, a state line that goes away or
/// a row that comes between. What the person opens beside it stays in place.
#[test]
fn an_answer_that_is_written_beside_a_press_is_followed_to_its_end() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Then {
        LastingKey,
        LastRowGoes,
        RowBetween,
        Opens,
        OpensGroup,
    }
    // The answer is the last row, or a state line stands after it, and the press is on it then.
    for has_state_line in [false, true] {
        for (after, then) in [0.5, 3.0, 20.0]
            .into_iter()
            .flat_map(|after| [Then::LastingKey, Then::LastRowGoes, Then::RowBetween].map(|then| (after, then)))
            .chain([(FRAME, Then::Opens), (0.8, Then::Opens), (FRAME, Then::OpensGroup)])
        {
            let context = format!("a state line: {has_state_line}, {then:?} after {after}");
            let mut rows = Rows::new(500).in_frame();
            let mut window = window();
            window.list_mut().follow_end();
            let answer = if has_state_line { 498 } else { 499 };
            // A word more now and then, which makes a line or not.
            let write = |rows: &Rows, step: i32| _ = rows.edits.borrow_mut().insert(answer, 1 + (step / 15 % 2) as u32);
            for step in 0..60 {
                write(&rows, step);
                painted_with(&mut window, &rows, 1, f64::from(step) * FRAME);
            }
            let opens = matches!(then, Then::Opens | Then::OpensGroup);
            let pressed = if opens && has_state_line { 497 } else { 498 };
            let (start, frames) = (59.0 * FRAME, (after / FRAME).round() as i32);
            window.act_on(&pressed, start);
            let mut top = 0.0;
            for frame in 1..=frames {
                write(&rows, 59 + frame);
                if frame == frames {
                    let at = rows.keys.iter().position(|key| *key == pressed).unwrap();
                    match then {
                        Then::LastingKey => {
                            let at = rows.keys.iter().position(|key| *key == answer).unwrap();
                            rows.keys[at] = 100_001;
                        }
                        Then::LastRowGoes => _ = rows.keys.pop(),
                        Then::RowBetween => rows.keys.insert(at + 1, 100_001),
                        Then::Opens => rows.write(pressed),
                        Then::OpensGroup => rows.keys.insert(at + 1, 100_001),
                    }
                }
                let shown = painted_with(&mut window, &rows, 1, start + f64::from(frame) * FRAME);
                let now = seen(&shown, &rows).iter().find(|row| row.0 == pressed).map(|row| row.1);
                if frame < frames || !opens {
                    assert!(window.list().follows_end() && window.list().at_end(), "{context}, frame {frame}");
                } else {
                    assert!(!window.list().follows_end(), "{context}");
                    assert!(frames == 1 || now.is_some_and(|now| (now - top).abs() < 1e-3), "{context}: from {top} to {now:?}");
                }
                top = now.unwrap_or(f64::NAN);
            }
        }
    }
}

/// Where the source says which rows are live, an answer that goes on after any pause is followed, wherever the person pressed
/// just before: on "Copy" in it, or on the message above it. So is what ends the pause in another way. What the person opens
/// above it stays in place, and so does what they open in the answer itself where the app holds that.
#[test]
fn a_live_answer_that_goes_on_after_a_pause_is_followed_whatever_was_pressed() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Then {
        /// The last row goes on, with more than what it had: an answer, or a "Thinking" that turns into one.
        GoesOn,
        /// It says its last words, and is done in the same frame.
        Ends,
        /// It was done, and goes on again.
        StartsAgain,
        /// A row comes between the answer and the state line after it.
        RowBeforeStateLine,
        /// Or between the message that was pressed and the answer after it.
        RowBeforeAnswer,
        RowBeforeAnswerWaitsForFace,
        /// The row that comes is the live one, as a tool that works.
        LiveRow,
        LastingKey,
        OpensMessage,
        OpensAnswerHeld,
    }
    use Then::*;
    for pause in [0.5, 3.0, 10.0] {
        for after in [0.05, 0.33, 0.75] {
            for then in [
                GoesOn,
                Ends,
                StartsAgain,
                RowBeforeStateLine,
                RowBeforeAnswer,
                RowBeforeAnswerWaitsForFace,
                LiveRow,
                LastingKey,
                OpensMessage,
                OpensAnswerHeld,
            ] {
                let context = format!("{then:?}, {after} s after a press in a pause of {pause} s");
                let mut rows = Rows::new(500).in_frame();
                let has_state_line = then == RowBeforeStateLine;
                let answer = if has_state_line { 498 } else { 499 };
                rows.live = Some(vec![answer, 499]);
                let mut window = window();
                window.list_mut().follow_end();
                let mut now = 0.0;
                for step in 0..30 {
                    if step % 10 == 0 {
                        rows.write(answer);
                    }
                    now += FRAME;
                    painted_with(&mut window, &rows, 1, now);
                }
                now += pause;
                if matches!(then, StartsAgain | LiveRow) {
                    rows.live = Some(Vec::new());
                }
                let before = painted_with(&mut window, &rows, 1, now);
                let is_above = matches!(then, RowBeforeAnswer | RowBeforeAnswerWaitsForFace | LiveRow | LastingKey | OpensMessage);
                let pressed = if is_above { 498 } else { answer };
                let top = |shown: &Arranged<u64>, rows: &Rows| seen(shown, rows).iter().find(|row| row.0 == pressed).map(|row| row.1);
                let was = top(&before, &rows);
                window.act_on(&pressed, now);
                painted_with(&mut window, &rows, 1, now + FRAME);
                match then {
                    GoesOn => rows.write(answer),
                    Ends => {
                        rows.write(answer);
                        rows.live = Some(Vec::new());
                    }
                    StartsAgain => {
                        rows.write(answer);
                        rows.live = Some(vec![answer]);
                    }
                    RowBeforeStateLine | RowBeforeAnswer => rows.keys.insert(499, 100_001),
                    RowBeforeAnswerWaitsForFace => {
                        rows.loading.set(true);
                        rows.keys.insert(499, 100_000);
                    }
                    LiveRow => {
                        rows.keys.insert(499, 100_001);
                        rows.live = Some(vec![100_001]);
                    }
                    LastingKey => {
                        rows.keys[499] = 100_001;
                        rows.live = Some(vec![100_001]);
                    }
                    OpensMessage => rows.write(pressed),
                    OpensAnswerHeld => {
                        window.list_mut().hold(&pressed);
                        rows.write(pressed);
                    }
                }
                let shown = painted_with(&mut window, &rows, 1, now + after);
                let opens = matches!(then, OpensMessage | OpensAnswerHeld);
                assert_eq!(window.list().follows_end(), !opens, "{context}");
                assert!(shown.opened.is_empty(), "{context}: nobody opened it");
                if opens {
                    assert_eq!(top(&shown, &rows), was, "{context}");
                } else {
                    assert!(window.list().at_end(), "{context}");
                }
            }
        }
    }
}

/// Long after a press the app adds rows after that row by itself, before the frame that tells how late it is: the list follows
/// its end still. And in the middle of the list the row that covers most of the view keeps its place again, as without a press.
#[test]
fn a_press_long_ago_has_no_part_in_what_changes() {
    let mut rows = Rows::new(500).in_frame();
    let mut window = window();
    window.list_mut().follow_end();
    painted_with(&mut window, &rows, 1, 0.0);
    window.act_on(&497, 0.0);
    painted_with(&mut window, &rows, 1, FRAME);
    rows.keys.insert(498, 100_001);
    window.list_mut().splice(498..498, [craft_behavior::RowEntry::pending(100_001, 40.0)]);
    painted_with(&mut window, &rows, 1, 5.0);
    assert!(window.list().follows_end() && window.list().at_end());

    window.list_mut().reveal(&101, craft_behavior::RevealAlign::Start);
    let before = painted_with(&mut window, &rows, 1, 6.0);
    let largest = seen(&before, &rows).into_iter().filter(|row| row.1 + f64::from(row.2) <= 500.0).max_by(|a, b| a.2.total_cmp(&b.2)).unwrap();
    assert!(largest.0 > 102);
    window.act_on(&101, 6.0);
    painted_with(&mut window, &rows, 1, 6.0 + FRAME);
    rows.write(102);
    let shown = painted_with(&mut window, &rows, 1, 12.0);
    assert_ne!(shows(&shown, &rows, 102), shows(&before, &rows, 102));
    let now = seen(&shown, &rows).into_iter().find(|row| row.0 == largest.0).unwrap();
    assert!((now.1 - largest.1).abs() < 1e-3, "{largest:?} to {now:?}");
}

/// The row that the person opens is held also where all faces are others in the same frame, or come from another place.
#[test]
fn a_row_that_is_opened_is_held_while_the_faces_change() {
    for shelf in [0, 7] {
        let rows = Rows::new(500).in_frame();
        let mut window = window();
        painted_with(&mut window, &rows, 1, 0.0);
        window.list_mut().reveal(&101, craft_behavior::RevealAlign::Start);
        window.list_mut().scroll_by(-30.0);
        let shown = painted_with(&mut window, &rows, 1, 0.0);
        // One that is not the largest, with a larger one after it.
        let there = seen(&shown, &rows);
        let nth = (1..there.len() - 1).find(|at| there[*at].2 < there[at + 1].2).unwrap();
        let (key, top, _) = there[nth];
        assert!(window.list_mut().hold(&key));
        rows.write(key);
        let arranged = window.arrange(&rows, wide(400.0).faces(FacesNow::new(shelf, 0, 2)), VIEW, FRAME);
        assert!(window.painted(&arranged));
        assert_eq!(window.list().held_row(), Some(&key), "shelf {shelf}");
        let now = seen(&arranged, &rows).iter().find(|row| row.0 == key).map(|row| row.1);
        assert!(now.is_some_and(|now| (now - top).abs() < 1e-3), "shelf {shelf}: {key} went from {top} to {now:?}");
    }
}

/// An answer that a worker gives for a row that is on screen in its old look, or that waits with an old text, changes nothing.
#[test]
fn an_answer_for_a_row_that_keeps_its_look_changes_nothing() {
    let rows = Rows::new(500).in_frame();
    let mut window = window();
    painted_with(&mut window, &rows, 1, 0.0);
    let shown = painted_with(&mut window, &rows, 1, 0.0);
    let (key, _, height) = *seen(&shown, &rows).iter().find(|row| waits(row.0)).unwrap();
    let with = wide(400.0).faces(FacesNow::new(0, 0, 9));
    window.arrange(&rows, with, VIEW, FRAME);
    assert!(window.earlier_faces(&key).is_some());
    let mut work = window.take_work(&rows, 1).unwrap();
    work.rows = vec![craft_behavior::WorkRow { key, ..work.rows[0].clone() }];
    let answer = window.answer(&work, &work.rows[0], rows.measured(key, &with));
    assert_eq!(answer, MeasureResult::Stale);
    let after = window.arrange(&rows, with, VIEW, FRAME);
    assert_eq!(shows(&after, &rows, key), Some(height));
}

/// An answer that was measured before a face came counts where the face changes nothing. Where it may, the row is given out
/// again.
#[test]
fn an_answer_from_before_a_face_came_counts_only_where_the_face_changes_nothing() {
    let rows = Rows::new(40);
    let mut window = window();
    let with = |face: u64| wide(400.0).faces(FacesNow::new(0, 0, face));
    window.arrange(&rows, with(1), VIEW, 0.0);
    let work = window.take_work(&rows, 1_000).unwrap();
    window.arrange(&rows, with(2), VIEW, FRAME);
    for row in &work.rows {
        let answer = window.answer(&work, row, rows.measured(row.key, &work.extent_key));
        assert_eq!(answer, if waits(row.key) { MeasureResult::Stale } else { MeasureResult::Set }, "row {}", row.key);
    }
    let again = window.take_work(&rows, 1_000).unwrap().rows;
    assert_eq!(again.len(), 8);
    assert!(again.iter().all(|row| waits(row.key)), "{again:?}");
}

#[test]
fn a_source_that_changed_without_a_word_is_shown_as_it_is_and_what_was_in_view_stays() {
    let mut rows = Rows::new(300);
    let mut window = window();
    ready(&mut window, &rows, 400.0, 0.0);
    window.list_mut().scroll_by(5_000.0);
    let before = seen(&ready(&mut window, &rows, 400.0, LATER), &rows);
    let kept = before[2];

    // More above the view, the row under it gone, and two that changed places: with another number of rows and then with the
    // same.
    rows.keys.splice(3..3, 1_000..1_040);
    let after = seen(&ready(&mut window, &rows, 400.0, 2.0 * LATER), &rows);
    assert!(same_places(&after, &before));
    let at = rows.keys.iter().position(|key| *key == kept.0).unwrap();
    rows.keys.swap(at + 1, at + 2);
    let after = ready(&mut window, &rows, 400.0, 3.0 * LATER);
    // The keys of rows far from the view may not be read yet.
    assert_eq!(window.list().len(), rows.keys.len());
    assert!((0..rows.keys.len()).all(|at| window.list().key_at(at).is_none_or(|key| *key == rows.keys[at])));
    assert_eq!(seen(&after, &rows).iter().find(|row| row.0 == kept.0).unwrap().1, kept.1);
    rows.keys.truncate(2);
    assert_eq!(seen(&ready(&mut window, &rows, 400.0, 4.0 * LATER), &rows).len(), 2);
    rows.keys.clear();
    assert!(ready(&mut window, &rows, 400.0, 5.0 * LATER).rows.is_empty());
}

#[test]
fn a_key_that_is_there_twice_costs_one_pass_and_no_more() {
    let mut rows = Rows::new(5_000).in_frame();
    rows.keys[4_000] = 7;
    let mut window = window().budget(100);
    ready(&mut window, &rows, 400.0, 0.0);
    rows.reads.set(0);
    let shown = frame(&mut window, &rows, 400.0, LATER);
    assert_eq!(shown.showing, Showing::Rows);
    assert!(rows.reads.get() < 500, "read {} rows", rows.reads.get());
}

#[test]
fn a_thumb_drag_that_is_given_up_goes_back_and_one_that_is_not_stays() {
    for cancelled in [true, false] {
        let rows = Rows::new(500).in_frame();
        let mut window = window().budget(100);
        ready(&mut window, &rows, 400.0, 0.0);
        window.list_mut().scroll_by(3_000.0);
        let before = seen(&ready(&mut window, &rows, 400.0, LATER), &rows);
        window.press_thumb();
        window.drag_thumb(0.4);
        let dragged = seen(&ready(&mut window, &rows, 400.0, 2.0 * LATER), &rows);
        assert!(dragged[0].0 > before[0].0 + 50);
        assert!(window.is_thumb_held());
        window.release_thumb(cancelled);
        assert!(!window.is_thumb_held());
        let after = seen(&ready(&mut window, &rows, 400.0, 3.0 * LATER), &rows);
        assert!(same_places(&after, if cancelled { &before } else { &dragged }));
    }
}

#[test]
fn a_press_finds_the_row_that_was_painted_there() {
    let rows = Rows::new(500).in_frame();
    let mut window = window().budget(100);
    ready(&mut window, &rows, 400.0, 0.0);
    window.list_mut().scroll_by(1_000.0);
    let before = seen(&ready(&mut window, &rows, 400.0, LATER), &rows);
    window.list_mut().scroll_by(333.0);
    let next = window.arrange(&rows, wide(400.0), VIEW, 2.0 * LATER);
    for (key, top, height) in before {
        let y = (top + f64::from(height) / 2.0).clamp(1.0, f64::from(VIEW) - 1.0);
        let offset = window.seen_offset(&next, y).unwrap();
        assert_eq!(next.extents.at(offset + y).map(|(at, _)| rows.keys[at]), Some(key));
    }
}

/// A source that keeps the heights itself forgets those that rest on a face when one comes. The rows are measured again,
/// although they show what they showed before.
#[test]
fn a_height_the_source_takes_back_is_measured_again() {
    let rows = Rows { kept: Some(RefCell::default()), ..Rows::new(300) };
    let mut window = window();
    let with = |face: u64| wide(400.0).faces(FacesNow::new(0, 0, face));
    let settle = |window: &mut RowWindow<u64>, face: u64, now: f64| {
        for _ in 0..50 {
            let arranged = window.arrange(&rows, with(face), VIEW, now);
            assert!(window.painted(&arranged));
            if arranged.showing == Showing::Rows {
                return seen(&arranged, &rows);
            }
            let work = window.take_work(&rows, 20).unwrap();
            // The heights go to the source, and only the source has them.
            let kept = rows.kept.as_ref().unwrap();
            kept.borrow_mut().extend(work.rows.iter().map(|row| (row.key, (rows.measured(row.key, &with(face)), with(face).faces))));
            window.list_mut().forget_work();
        }
        panic!("the rows never came");
    };
    let before = settle(&mut window, 1, 0.0);
    assert!(before.iter().any(|row| waits(row.0)));
    // Not those that are seen.
    assert_eq!(settle(&mut window, 30, LATER), before);
    window.list_mut().reveal(&150, craft_behavior::RevealAlign::Start);
    settle(&mut window, 30, LATER);
    settle(&mut window, 30, LATER);
    window.list_mut().scroll_by(-1e9);
    for (key, _, height) in settle(&mut window, 30, LATER) {
        assert_eq!(height, rows.height(key, 400.0) + if waits(key) { 30.0 } else { 0.0 }, "row {key}");
    }
    // One that the source forgets for a reason of its own is not known either.
    rows.kept.as_ref().unwrap().borrow_mut().clear();
    assert_ne!(window.arrange(&rows, with(30), VIEW, 2.0 * LATER).showing, Showing::Rows);
}

/// While the width changes with every frame, and while a row is written with every frame, each frame shows the rows as they
/// are. The worker is always a frame late.
#[test]
fn a_frame_shows_a_new_width_and_a_new_text_at_once() {
    let rows = Rows::new(500).in_frame();
    let mut window = window();
    window.list_mut().follow_end();
    ready(&mut window, &rows, 400.0, 0.0);
    let last = *rows.keys.last().unwrap();
    let mut late = window.take_work(&rows, 20).unwrap();
    for step in 1..=150 {
        let width = 400.0 + (step % 75) as f32 * 4.0;
        rows.write(last);
        let shown = frame(&mut window, &rows, width, f64::from(step) * FRAME);
        assert_eq!((shown.showing, shown.width), (Showing::Rows, width), "step {step}");
        let shown = seen(&shown, &rows);
        assert_eq!(shown.last().unwrap(), &(last, f64::from(VIEW - rows.height(last, width)), rows.height(last, width)));
        assert!(shown.iter().all(|row| row.2 == rows.height(row.0, width)));
        for row in &late.rows {
            window.answer(&late, row, rows.measured(row.key, &late.extent_key));
        }
        late = window.take_work(&rows, 20).unwrap();
    }
}

/// Rows that nobody measures give way to placeholders after a few frames, also where the person moved nothing, by the clock
/// and by the number of frames. A slow row that is on screen is measured in the frame.
#[test]
fn a_frame_is_held_for_a_few_frames_only() {
    for step in [FRAME, 0.0001] {
        let rows = Rows::new(500);
        let mut window = window();
        ready(&mut window, &rows, 400.0, 0.0);
        let mut held = 0;
        for at in 0..100 {
            let shown = frame(&mut window, &rows, 300.0 - at as f32, LATER + f64::from(at) * step);
            if shown.showing == Showing::Held {
                assert_eq!(held, at, "once there are placeholders no older frame comes back");
                assert!(shown.wake.is_some());
                held += 1;
            }
        }
        assert!((1..=10).contains(&held), "{held} frames");
    }

    let rows = Rows { slow: true, ..Rows::new(500).in_frame() };
    let mut window = window();
    assert_eq!(frame(&mut window, &rows, 400.0, 0.0).showing, Showing::Placeholders);
    assert_eq!(rows.measures.get(), 0, "a frame has no time for them");
    let before = seen(&ready(&mut window, &rows, 400.0, FRAME), &rows);
    rows.write(before[0].0);
    let after = frame(&mut window, &rows, 400.0, LATER);
    assert_eq!(after.showing, Showing::Rows);
    assert!(seen(&after, &rows)[0].2 > before[0].2);
}

/// The rows of the last frame are held where they were, also when they changed places or came apart since.
#[test]
fn rows_that_change_places_are_held_without_a_row_over_another() {
    let mut rows = Rows::new(300);
    let mut window = window();
    ready(&mut window, &rows, 400.0, 0.0);
    window.list_mut().scroll_by(5_000.0);
    let before = seen(&ready(&mut window, &rows, 400.0, LATER), &rows);
    let at = rows.keys.iter().position(|key| *key == before[1].0).unwrap();
    rows.keys.swap(at, at + 1);
    rows.keys.splice(at + 2..at + 2, 1_000..1_003);
    let held = frame(&mut window, &rows, 400.0, 2.0 * LATER);
    assert_eq!(held.showing, Showing::Held);
    let shown = seen(&held, &rows);
    // One of the two that changed places waits, with its room empty; the others are where they were.
    let placed: Vec<_> = shown.iter().filter(|row| row.2 > 0.0 && row.0 < 1_000 && before.contains(row)).collect();
    assert_eq!(placed.len(), before.len() - 1, "{shown:?} of {before:?}");
    assert!(held.rows.is_sorted());
}

/// A height that a frame measured is there when the width comes back.
#[test]
fn a_height_measured_in_a_frame_is_remembered() {
    let rows = Rows::new(300).in_frame();
    let mut window = window().budget(0);
    frame(&mut window, &rows, 400.0, 0.0);
    frame(&mut window, &rows, 300.0, LATER);
    rows.measures.set(0);
    assert_eq!(frame(&mut window, &rows, 400.0, 2.0 * LATER).showing, Showing::Rows);
    assert_eq!(rows.measures.get(), 0);
}

/// An answer is of what the row showed when the work was taken.
#[test]
fn an_answer_for_an_older_text_does_not_count_for_the_new_one() {
    let rows = Rows::new(4);
    let mut window = window();
    frame(&mut window, &rows, 400.0, 0.0);
    let work = window.take_work(&rows, 10).unwrap();
    let heights: Vec<f32> = work.rows.iter().map(|row| rows.height(row.key, 400.0)).collect();
    rows.write(2);
    for (row, height) in work.rows.iter().zip(heights) {
        window.answer(&work, row, height);
    }
    let shown = ready(&mut window, &rows, 400.0, FRAME);
    assert!(seen(&shown, &rows).iter().all(|row| row.2 == rows.height(row.0, 400.0)));
    // All is measured, and nothing is given out again and again.
    assert!(window.take_work(&rows, 10).unwrap().rows.is_empty());
}

/// A list of more rows than are read at once goes to a row it never read: revealed, restored before the first frame, and
/// with the key of a row that is not there.
#[test]
fn a_row_that_was_never_read_is_found_through_the_source() {
    let rows = Rows::new(20_000).in_frame();
    let mut window = window();
    frame(&mut window, &rows, 400.0, 0.0);
    assert!(window.list_mut().reveal(&12_345, craft_behavior::RevealAlign::Start));
    let shown = seen(&frame(&mut window, &rows, 400.0, FRAME), &rows);
    assert_eq!((shown[0].0, shown[0].1), (12_345, 0.0));
    window.list_mut().reveal(&99_999, craft_behavior::RevealAlign::Start);
    assert!(same_places(&seen(&frame(&mut window, &rows, 400.0, 2.0 * FRAME), &rows), &shown), "no such row");
    let saved = window.list().position().unwrap();

    let mut again = RowWindow::new(ListWindow::new(f64::from(VIEW), Overscan::default()).end_anchored());
    again.restore(&saved);
    assert!(same_places(&seen(&frame(&mut again, &rows, 400.0, 0.0), &rows), &shown));
}

/// Any changes of a long list that nobody tells of, with scrolling: a frame shows the rows of the source at their heights, one
/// after the other, and the row that covered most of the view stays. In the end all rows have the heights they should.
#[test]
fn a_long_list_that_is_read_as_it_is_needed_shows_what_the_source_has() {
    for seed in 1..=60_u64 {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut random = |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as usize
        };
        let mut rows = Rows::new(600 + random(2_000) as u64).in_frame();
        let mut window = window();
        let mut shown = frame(&mut window, &rows, 400.0, 0.0);
        let mut next = 1_000_000_u64;
        for step in 1..80 {
            let before = seen(&shown, &rows);
            let mut moved = false;
            let came: Vec<u64> = (0..random(6) as u64).map(|nth| next + nth).collect();
            next += 100;
            let at = random(rows.keys.len());
            match random(13) {
                9 => {
                    rows.keys.splice(0..0, came);
                    rows.keys.insert(at, next + 50);
                    rows.keys.push(next + 51);
                }
                10 => rows.keys.retain(|key| key % 7 != 0),
                11 => {
                    let other = random(rows.keys.len());
                    let row = rows.keys.remove(at);
                    rows.keys.insert(other.min(rows.keys.len()), row);
                }
                12 => {
                    rows.keys.remove(at);
                    rows.keys.extend(came);
                }
                0 => rows.keys.extend(came),
                1 => drop(rows.keys.splice(0..0, came)),
                2 => drop(rows.keys.splice(at..at, came)),
                3 => drop(rows.keys.splice(at..(at + random(5)).min(rows.keys.len()), came)),
                4 => rows.write(rows.keys[at]),
                5 => {
                    // Two changes at once, and rows that change places.
                    let other = random(rows.keys.len());
                    rows.keys.swap(at, other);
                    rows.keys.extend(came);
                }
                6 => {
                    window.press_thumb();
                    window.drag_thumb(random(100) as f64 / 100.0 - 0.5);
                    window.release_thumb(false);
                    moved = true;
                }
                7 => {
                    window.list_mut().scroll_by(random(30_000) as f64 - 15_000.0);
                    moved = true;
                }
                _ => {
                    work(&mut window, &rows, random(200));
                }
            }
            shown = frame(&mut window, &rows, 400.0, f64::from(step));
            assert_eq!(shown.showing, Showing::Rows, "seed {seed}, step {step}");
            let after = seen(&shown, &rows);
            assert!(after.iter().all(|row| row.2 == rows.measured(row.0, &wide(400.0)).extent), "seed {seed}, step {step}: {after:?}");
            assert!(after.windows(2).all(|pair| (pair[0].1 + f64::from(pair[0].2) - pair[1].1).abs() < 1e-3));
            assert!(after[0].1 <= 0.0 && after.last().is_some_and(|row| row.1 + f64::from(row.2) >= f64::from(VIEW)));
            for (key, at) in after.iter().zip(&shown.rows) {
                assert_eq!(window.list().index_of(&key.0), rows.index_of(&key.0), "seed {seed}, step {step}, position {at}");
            }
            let is_at_an_end = window.list().at_end() || window.list().offset() <= 0.0 || before[0].0 == rows.keys[0];
            if !moved && !is_at_an_end {
                let stays = before.iter().find(|row| row.1 >= 0.0 && rows.keys.contains(&row.0));
                if let Some(row) = stays.filter(|_| before.iter().all(|row| rows.keys.contains(&row.0) && rows.edits(row.0) == 0)) {
                    let now = after.iter().find(|now| now.0 == row.0);
                    // Rows that came between two in view push one side away, so any of those that were in view may stay.
                    let any = before.iter().any(|row| after.iter().any(|now| now.0 == row.0 && (now.1 - row.1).abs() < 1e-3));
                    assert!(any, "seed {seed}, step {step}: {row:?} became {now:?}: {before:?} to {after:?}");
                }
            }
        }
        while !window.take_work(&rows, 5_000).is_some_and(|work| {
            work.rows.iter().for_each(|row| {
                window.answer(&work, row, rows.measured(row.key, &wide(400.0)));
            });
            !work.more && work.rows.is_empty()
        }) {}
        let total: f64 = rows.keys.iter().map(|key| f64::from(rows.measured(*key, &wide(400.0)).extent)).sum();
        let far = (window.list().total() - total).abs();
        // A row that was written, or replaced twice over, out of view is found when the view comes there.
        assert!(far <= 72.0 * 80.0, "seed {seed}: {far} points of {total}");
    }
}

/// Several changes at once that nobody tells of, in lists of a thousand and of a million rows: a frame reads as much of
/// both, the rows in view stay, and the list has the rows of the source from then on.
#[test]
fn no_change_of_a_long_list_costs_a_pass_over_it() {
    let far = |len: u64| len as usize / 10;
    type Change = (&'static str, fn(&mut Vec<u64>, usize), bool);
    let changes: [Change; 8] = [
        (
            "both ends",
            |keys, _| {
                keys.splice(0..0, 2_000_000..2_000_050);
                keys.push(3_000_000);
            },
            true,
        ),
        (
            "both ends shorter",
            |keys, _| {
                keys.drain(..50);
                keys.pop();
            },
            true,
        ),
        (
            "far insert and append",
            |keys, far| {
                keys.insert(far, 2_000_000);
                keys.push(3_000_000);
            },
            true,
        ),
        (
            "far removal and append",
            |keys, far| {
                keys.remove(far);
                keys.push(3_000_000);
            },
            true,
        ),
        ("filter", |keys, _| keys.retain(|key| key % 3 == 0), true),
        ("no filter", |keys, _| *keys = (0..keys.len() as u64 * 3).collect(), true),
        ("order", |keys, _| keys.reverse(), false),
        (
            "move",
            |keys, far| {
                let row = keys.remove(far);
                keys.insert(far * 3, row);
            },
            true,
        ),
    ];
    for (what, change, stays) in changes {
        let mut counts = Vec::new();
        for len in [2_000_u64, 1_000_000] {
            let mut rows = Rows::new(len).in_frame();
            if what == "no filter" {
                rows.keys = (0..len).filter(|key| key % 3 == 0).collect();
            }
            rows.index();
            let mut window = window();
            frame(&mut window, &rows, 400.0, 0.0);
            // Rows all over the list were seen.
            for at in 0..20 {
                window.list_mut().reveal(&(rows.keys[rows.keys.len() * at / 20]), craft_behavior::RevealAlign::Start);
                frame(&mut window, &rows, 400.0, FRAME * at as f64);
            }
            window.list_mut().reveal(&(len / 2 / 3 * 3), craft_behavior::RevealAlign::Center);
            let before = seen(&frame(&mut window, &rows, 400.0, LATER), &rows);
            change(&mut rows.keys, far(len));
            rows.index();
            rows.reads.set(0);
            let after = frame(&mut window, &rows, 400.0, 2.0 * LATER);
            counts.push(rows.reads.get());
            assert_eq!((after.showing, window.list().len()), (Showing::Rows, rows.keys.len()), "{what}");
            let after = seen(&after, &rows);
            let held = before.iter().any(|row| after.iter().any(|now| now.0 == row.0 && (now.1 - row.1).abs() < 1e-3));
            assert!(held, "{what}: {before:?} became {after:?}");
            if stays && !what.contains("filter") {
                assert!(same_places(&after, &before), "{what}: {before:?} became {after:?}");
            }
            // The next frames, there and elsewhere, need no more.
            rows.reads.set(0);
            window.list_mut().scroll_by(5_000.0);
            let next = seen(&frame(&mut window, &rows, 400.0, 3.0 * LATER), &rows);
            assert!(rows.reads.get() < 3_000, "{what}: {} reads", rows.reads.get());
            assert!(next.iter().all(|row| window.list().index_of(&row.0) == rows.places.get(&row.0).copied()), "{what}");
        }
        assert!(counts[1] < counts[0] * 3 + 100 && counts[1] < 10_000, "{what}: {counts:?}");
    }
}

/// A filter goes, and rows come between all that are in view: the frame reads those it needs, however many came.
#[test]
fn rows_that_come_in_many_places_are_read_when_they_are_needed() {
    let counted = |apart: u64| {
        let all: Vec<u64> = (0..20_000).collect();
        let mut rows = Rows::new(20_000).in_frame();
        rows.keys.retain(|key| key % apart == 0);
        rows.index();
        let mut window = window();
        frame(&mut window, &rows, 400.0, 0.0);
        window.list_mut().scroll_by(5_000.0);
        frame(&mut window, &rows, 400.0, LATER / 2.0);
        rows.keys = all;
        rows.index();
        rows.reads.set(0);
        let shown = frame(&mut window, &rows, 400.0, LATER);
        assert_eq!((shown.showing, window.list().len()), (Showing::Rows, 20_000));
        rows.reads.get()
    };
    for apart in [10, 100, 1_000] {
        let reads = counted(apart);
        assert!(reads < 20_000 / 10, "{reads} reads with {apart} rows from one that stayed to the next");
    }
}

/// What a frame reads of the source does not grow with the source, in the first frame and in the frame after any common
/// change, told or not.
#[test]
fn a_frame_reads_the_rows_near_the_view_only() {
    let counted = |len: u64| -> Vec<usize> {
        let mut rows = Rows::new(len).in_frame();
        let mut window = window().budget(1_000);
        let mut counts = Vec::new();
        frame(&mut window, &rows, 400.0, 0.0);
        counts.push(rows.reads.get());
        ready(&mut window, &rows, 400.0, 0.0);
        let mut count = |window: &mut RowWindow<u64>, rows: &Rows, width: f32| {
            rows.reads.set(0);
            let now = LATER * (counts.len() + 1) as f64;
            assert_eq!(frame(window, rows, width, now).showing, Showing::Rows);
            counts.push(rows.reads.get());
        };
        count(&mut window, &rows, 400.0);
        window.list_mut().scroll_by(15_000.0);
        count(&mut window, &rows, 400.0);
        window.list_mut().reveal(&(len / 2), craft_behavior::RevealAlign::Center);
        count(&mut window, &rows, 400.0);
        rows.keys.push(len);
        window.list_mut().splice(len as usize..len as usize, [craft_behavior::RowEntry::pending(len, 60.0)]);
        count(&mut window, &rows, 400.0);
        window.list_mut().follow_end();
        count(&mut window, &rows, 400.0);
        count(&mut window, &rows, 310.0);
        // Not told.
        rows.keys.extend(len + 1..len + 4);
        count(&mut window, &rows, 310.0);
        rows.write(len + 3);
        count(&mut window, &rows, 310.0);
        *rows.keys.last_mut().unwrap() = 900_000_000;
        count(&mut window, &rows, 310.0);
        rows.keys.splice(0..0, 800_000_000..800_000_040);
        count(&mut window, &rows, 310.0);
        rows.keys.splice(3..3, 700_000_000..700_001_000);
        count(&mut window, &rows, 310.0);
        rows.keys.truncate(len as usize / 2);
        count(&mut window, &rows, 310.0);
        counts
    };
    let (few, many) = (counted(1_000), counted(200_000));
    // The rows met differ, as their heights do.
    assert!(few.iter().zip(&many).all(|(few, many)| *many < few * 2 + 50), "{few:?} and {many:?}");
}
