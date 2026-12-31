//! `RowWindow` over a source: what a frame shows while rows are measured late, when the source changes without a word, and
//! when the width changes; and how much of a source a frame reads.

use craft_behavior::{
    Arranged, ContentHash, DisplayOrder, ExtentKey, FacesNow, ItemLayout as _, ItemSource, ListWindow, MeasureId, MeasureResult, MeasuredExtent,
    MemoryExtentCache, Overscan, Reliance, RowExtent, RowWindow, ScrollPos, Showing,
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
    keyed: bool,
    reads: Cell<usize>,
    measures: Cell<usize>,
}

impl Rows {
    fn new(rows: u64) -> Self {
        Self { keys: (0..rows).collect(), edits: RefCell::default(), in_frame: false, keyed: true, reads: Cell::new(0), measures: Cell::new(0) }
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

impl DisplayOrder<u64> for Rows {
    fn len(&self) -> usize {
        self.keys.len()
    }

    fn key(&self, at: usize) -> u64 {
        self.reads.set(self.reads.get() + 1);
        self.keys[at]
    }
}

impl ItemSource<u64> for Rows {
    fn extent(&self, _: usize, _: &ExtentKey) -> RowExtent {
        RowExtent::Pending { guess: 60.0 }
    }

    fn content(&self, at: usize) -> Option<ContentHash> {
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
    for key in &work.keys {
        let at = rows.keys.iter().position(|row| row == key).unwrap();
        window.answer(&work, key, rows.content(at), rows.measured(*key, &work.extent_key));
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
fn a_frame_measures_no_more_rows_than_it_may_however_often_it_is_arranged() {
    let rows = Rows::new(500).in_frame();
    let mut window = window().budget(2);
    for call in 1..=3 {
        let arranged = window.arrange(&rows, wide(400.0), VIEW, 0.0);
        assert_eq!(rows.measures.get(), 2, "after call {call}");
        assert_eq!(arranged.wake, Some(0.0), "the rest comes with the next frame");
    }
    window.arrange(&rows, wide(400.0), VIEW, FRAME);
    assert_eq!(rows.measures.get(), 4);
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
    let answers: Vec<MeasureResult> =
        asked.keys.iter().map(|key| window.answer(&asked, key, rows.content(*key as usize), rows.height(*key, 400.0))).collect();
    assert!(answers.iter().all(|answer| *answer == MeasureResult::Stale));
    assert_ne!(window.arrange(&rows, wide(300.0), VIEW, 2.0 * FRAME).showing, Showing::Rows);
    assert_eq!(window.arrange(&rows, wide(400.0), VIEW, 3.0 * FRAME).showing, Showing::Rows);
}

/// When a face comes, the rows that wait for one are measured again and the others are not, also those that no memory of
/// heights has. The rows in view stay as they are until they all have their new heights.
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
        for key in &work.keys {
            assert_eq!(window.answer(&work, key, rows.content(*key as usize), rows.measured(*key, &work.extent_key)), MeasureResult::Set);
        }
        work.keys
    };
    paint(&mut window, 1, 0.0);
    assert_eq!(all(&mut window).len(), 300);
    window.list_mut().reveal(&150, craft_behavior::RevealAlign::Start);
    let before = seen(&paint(&mut window, 1, LATER), &rows);

    let held = paint(&mut window, 9, LATER + FRAME);
    assert_eq!((held.showing, seen(&held, &rows)), (Showing::Held, before.clone()));
    let mut again = all(&mut window);
    again.sort_unstable();
    assert_eq!(again, rows.keys.iter().copied().filter(|key| waits(*key)).collect::<Vec<_>>());
    let after = paint(&mut window, 9, LATER + 2.0 * FRAME);
    assert_eq!(after.showing, Showing::Rows);
    let after = seen(&after, &rows);
    assert_eq!(after[0].0, 150);
    for (key, _, height) in &after {
        assert_eq!(*height, rows.height(*key, 400.0) + if waits(*key) { 9.0 } else { 0.0 });
    }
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
    for key in &work.keys {
        let answer = window.answer(&work, key, rows.content(*key as usize), rows.measured(*key, &work.extent_key));
        assert_eq!(answer, if waits(*key) { MeasureResult::Stale } else { MeasureResult::Set }, "row {key}");
    }
    let again = window.take_work(&rows, 1_000).unwrap().keys;
    assert_eq!(again.len(), 8);
    assert!(again.iter().all(|key| waits(*key)), "{again:?}");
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
    let listed: Vec<u64> = (0..window.list().len()).map(|at| *window.list().key_at(at).unwrap()).collect();
    assert_eq!(listed, rows.keys);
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

/// What a frame reads of the source does not grow with the source, in the frame after any change that the list was told of.
#[test]
fn a_frame_reads_the_rows_near_the_view_only() {
    let counted = |len: u64| -> Vec<usize> {
        let mut rows = Rows::new(len).in_frame();
        let mut window = window().budget(1_000);
        ready(&mut window, &rows, 400.0, 0.0);
        let mut counts = Vec::new();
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
        counts
    };
    let (few, many) = (counted(1_000), counted(200_000));
    // The rows met differ, as their heights do.
    assert!(few.iter().zip(&many).all(|(few, many)| *many < few * 2 + 50), "{few:?} and {many:?}");
}
