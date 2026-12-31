//! `ListWindow` by what a person sees: the properties of the painted rows after any operations, with rows whose true
//! heights are far from their guesses, and the cases each rule was made for.

use craft_behavior::testing::moved_rows;
use craft_behavior::{BuiltRows, ListWindow, MeasureResult, Measurement, Overscan, PlacedRow, RevealAlign, RowEntry, SavedPosition, WindowRows};
use std::collections::HashMap;
use std::ops::Range;

/// A generator with a fixed seed (xorshift64*): every run gets the same input.
#[derive(Clone)]
struct Draws(u64);

impl Draws {
    /// A number from 0 to `most`.
    fn upto(&mut self, most: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        ((self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as usize) % (most + 1)
    }

    fn one_in(&mut self, chances: usize) -> bool {
        self.upto(chances - 1) == 0
    }
}

const ALIGNS: [RevealAlign; 4] = [RevealAlign::Start, RevealAlign::Center, RevealAlign::End, RevealAlign::Nearest];
const GUESS: f32 = 40.0;

type List = ListWindow<u64>;
type Built = BuiltRows<u64>;
type Change = fn(&mut List);

fn exact(rows: impl IntoIterator<Item = (u64, f32)>) -> Vec<RowEntry<u64>> {
    rows.into_iter().map(|(key, extent)| RowEntry::exact(key, extent, 0)).collect()
}

fn guessed(keys: Range<u64>) -> impl Iterator<Item = RowEntry<u64>> {
    keys.map(|key| RowEntry::pending(key, GUESS))
}

/// A list of measured rows `height` long.
fn even(rows: u64, height: f32, view: f64) -> List {
    let mut list = ListWindow::new(view, Overscan::default());
    list.splice(0..0, exact((0..rows).map(|key| (key, height))));
    list
}

/// What is painted once the rows it needs are measured, all `height` long.
fn painted(list: &mut List, height: f32) -> Built {
    list.window_with(100_000, |_| Measurement::new(height, 1)).ready().unwrap()
}

fn tops(built: &Built) -> Vec<(u64, f64)> {
    built.rows.iter().map(|row| (row.key, row.top)).collect()
}

fn top(built: &Built, key: u64) -> f64 {
    built.rows.iter().find(|row| row.key == key).unwrap().top
}

fn now(list: &mut List) -> Built {
    list.window().ready().unwrap()
}

/// A list with what is true of it: the rows' order and heights, and whether the person's moves let it follow its end.
#[derive(Clone)]
struct World {
    draws: Draws,
    list: List,
    keys: Vec<u64>,
    grown: HashMap<u64, f32>,
    /// The first key of a row that got another.
    renamed: HashMap<u64, u64>,
    width: u64,
    view: f64,
    anchored: bool,
    following: bool,
    scrolled: bool,
    next: u64,
}

impl World {
    fn new(seed: u64, anchored: bool, start_attached: bool) -> Self {
        let mut draws = Draws(0x5eed_9a7f * seed);
        let overscan = Overscan::new(draws.upto(200) as f64, draws.upto(200) as f64);
        let mut list = ListWindow::new(500.0, overscan).start_attached(start_attached);
        if anchored {
            list = list.end_anchored();
        }
        let (grown, renamed) = (HashMap::new(), HashMap::new());
        Self { draws, list, keys: Vec::new(), grown, renamed, width: 1, view: 500.0, anchored, following: anchored, scrolled: false, next: 0 }
    }

    /// A height by the row and the width, far from the guess: every tenth 0, every tenth about as long as the view.
    fn height(&self, key: u64) -> f32 {
        let first = self.renamed.get(&key).copied().unwrap_or(key);
        let base = match first % 10 {
            0 => 0.0,
            1 => 350.0 + ((first * 7_919 + self.width * 104_729) % 40_009) as f32 / 100.0,
            _ => 1.0 + ((first * 7_919 + self.width * 104_729) % 15_013) as f32 / 100.0,
        };
        base + self.grown.get(&key).copied().unwrap_or(0.0)
    }

    fn measure(&mut self, key: u64, epoch: Option<u64>) {
        let measured = Measurement::new(self.height(key), self.width);
        assert_eq!(self.list.set_extent(&key, epoch.map_or(measured, |epoch| measured.answers(epoch))), MeasureResult::Set);
    }

    /// Measures what the window asks for, in any order, and checks what is then painted against the true heights.
    fn paint(&mut self) -> Built {
        let mut rounds = 0;
        let built = loop {
            match self.list.window() {
                WindowRows::Ready(built) => break built,
                WindowRows::NotReady(mut work) => {
                    assert!(!work.keys.is_empty(), "nothing to measure and nothing to paint");
                    while !work.keys.is_empty() {
                        let key = work.keys.swap_remove(self.draws.upto(work.keys.len() - 1));
                        assert_eq!(self.list.stamp(&key), None, "row {key} was measured before");
                        self.measure(key, Some(work.epoch));
                    }
                }
            }
            rounds += 1;
            assert!(rounds <= self.keys.len(), "it does not settle");
        };
        self.check(&built);
        built
    }

    fn check(&self, built: &Built) {
        assert_eq!((self.list.len(), built.rows.is_empty()), (self.keys.len(), self.keys.is_empty()));
        assert_eq!(built.range.clone().filter_map(|at| self.list.key_at(at).copied()).collect::<Vec<_>>(), self.keys[built.range.clone()]);
        let shown: Vec<u64> = self.keys[built.range.clone()].iter().copied().filter(|&key| self.height(key) > 0.0).collect();
        let keys: Vec<u64> = built.rows.iter().map(|row| row.key).collect();
        assert!(keys == shown || (shown.is_empty() && keys.len() <= 1), "{keys:?} for {shown:?}");
        for pair in built.rows.windows(2) {
            assert_eq!(pair[1].top, pair[0].top + f64::from(pair[0].extent), "a gap after row {}", pair[0].key);
        }
        for row in &built.rows {
            assert_eq!((row.extent, row.stamp), (self.height(row.key), self.width));
        }
        if let (Some(first), Some(last)) = (built.rows.first(), built.rows.last()) {
            let starts = self.keys[..built.range.start].iter().all(|&key| self.height(key) == 0.0);
            let ends = self.keys[built.range.end..].iter().all(|&key| self.height(key) == 0.0);
            let bottom = last.top + f64::from(last.extent);
            assert!(first.top <= 0.0 && (starts || first.top <= 0.0) && (ends || bottom >= self.view), "the view is not filled");
            assert!(bottom >= self.view || (starts && ends && first.top == 0.0), "room past the end");
        }
    }

    /// Whether the content has nothing more before or after the view.
    fn edges(&self, built: &Built) -> (bool, bool) {
        let starts = self.keys[..built.range.start].iter().all(|&key| self.height(key) == 0.0);
        let ends = self.keys[built.range.end..].iter().all(|&key| self.height(key) == 0.0);
        let bottom = built.rows.last().map_or(0.0, |row| row.top + f64::from(row.extent));
        (starts && built.rows.first().is_none_or(|row| row.top >= 0.0), ends && bottom <= self.view)
    }

    fn in_view(&self, built: &Built) -> Vec<(u64, f64)> {
        built.rows.iter().filter(|row| row.top < self.view && row.top + f64::from(row.extent) > 0.0).map(|row| (row.key, row.top)).collect()
    }

    /// A position in the list, mostly near the view.
    fn somewhere(&mut self, built: &Built) -> usize {
        let len = self.keys.len();
        if self.draws.one_in(3) { self.draws.upto(len) } else { (built.range.start + self.draws.upto(12)).saturating_sub(3).min(len) }
    }

    fn splice(&mut self, range: Range<usize>, count: usize) {
        let new: Vec<u64> = (self.next..self.next + count as u64).collect();
        self.next += count as u64;
        let measured = self.draws.one_in(2);
        let rows: Vec<_> = new
            .iter()
            .map(|&key| if measured { RowEntry::exact(key, self.height(key), self.width) } else { RowEntry::pending(key, GUESS) })
            .collect();
        assert_eq!(self.list.splice(range.clone(), rows), count);
        self.keys.splice(range, new);
    }

    /// A change that is not the person's. Gives the part of the view whose rows it must leave alone.
    fn change(&mut self, before: &mut Built) -> (&'static str, f64) {
        let at = self.somewhere(before);
        let key = self.keys.get(at).copied();
        let len = self.keys.len();
        match self.draws.upto(8) {
            0 => {
                let work = self.list.take_measure_work(20);
                work.keys.iter().for_each(|&key| self.measure(key, Some(work.epoch)));
                ("rows ahead are measured", self.view)
            }
            1 if key.is_some() => {
                *self.grown.entry(key.unwrap()).or_default() += 0.5 + self.draws.upto(200) as f32;
                self.measure(key.unwrap(), None);
                ("a row grows", self.view)
            }
            2 if len > 0 => {
                *self.grown.entry(self.keys[len - 1]).or_default() += 13.0;
                self.measure(self.keys[len - 1], None);
                ("the last row grows", self.view)
            }
            3 => {
                self.width += 1;
                self.list.mark_all_pending();
                ("the width changes", self.view)
            }
            4 => {
                let old = self.view;
                self.view = 100.0 + self.draws.upto(800) as f64;
                self.list.set_view(self.view);
                ("the view changes", old.min(self.view))
            }
            5 if key.is_some() => {
                let near: Vec<u64> = self.keys.iter().skip(at).take(4).copied().collect();
                self.list.mark_pending(&near);
                ("rows are marked", self.view)
            }
            6 if key.is_some() => {
                // The new key is as high as the old one.
                let (old, new) = (key.unwrap(), self.next);
                self.next += 1;
                self.renamed.insert(new, self.renamed.get(&old).copied().unwrap_or(old));
                if let Some(&grown) = self.grown.get(&old) {
                    self.grown.insert(new, grown);
                }
                assert!(self.list.rekey(&old, new) && !self.list.rekey(&old, new));
                self.keys[at] = new;
                before.rows.iter_mut().filter(|row| row.key == old).for_each(|row| row.key = new);
                ("a row gets another key", self.view)
            }
            _ => {
                let end = (at + self.draws.upto(4)).min(len);
                let count = self.draws.upto(if len < 60 { 12 } else { 4 });
                self.splice(at..end, count);
                ("rows are replaced", self.view)
            }
        }
    }

    /// A move of the person, painted and checked.
    fn act(&mut self, before: &Built) -> Built {
        let was = self.following;
        let fits = self.edges(before) == (true, true);
        match self.draws.upto(9) {
            0..=5 => {
                let far = if self.draws.one_in(4) { 3_000 } else { 200 };
                let deltas: Vec<f64> = (0..=self.draws.upto(2)).map(|_| (self.draws.upto(2 * far) as f64 - far as f64) / 4.0).collect();
                // Several notches in one direction before the next paint, or one.
                let deltas: Vec<f64> = deltas.iter().copied().filter(|delta| delta.signum() == deltas[0].signum() && *delta != 0.0).collect();
                deltas.iter().for_each(|&delta| self.list.scroll_by(delta));
                let (moved, after) = (-deltas.iter().sum::<f64>(), self.paint());
                let (start, end) = self.edges(&after);
                for (key, old) in self.in_view(before) {
                    if let Some(&(_, new)) = self.in_view(&after).iter().find(|row| row.0 == key) {
                        let went = new - old;
                        let at_edge = if moved > 0.0 { start } else { end };
                        assert!(went == moved || (at_edge && went * moved >= 0.0 && went.abs() < moved.abs()), "row {key} went {went} of {moved}");
                    }
                }
                self.scrolled |= moved != 0.0 && !(moved > 0.0 && self.edges(before).0);
                self.following = if moved > 0.0 { was && fits } else { was || (moved < 0.0 && self.anchored && end) };
                after
            }
            6 if !self.keys.is_empty() => {
                let at = self.somewhere(before).min(self.keys.len() - 1);
                let (key, align) = (self.keys[at], ALIGNS[self.draws.upto(3)]);
                assert!(self.list.reveal(&key, align));
                let after = self.paint();
                self.check_revealed(before, &after, key, align);
                self.scrolled = true;
                self.following = was && align == RevealAlign::Nearest && self.in_view(before) == self.in_view(&after);
                after
            }
            7 => {
                self.list.follow_end();
                (self.scrolled, self.following) = (true, true);
                self.paint()
            }
            8 => {
                self.list.stop_following();
                let after = self.paint();
                assert_eq!(tops(before), tops(&after));
                (self.scrolled, self.following) = (self.scrolled || was, false);
                after
            }
            _ => {
                let (from, share) = (self.list.thumb().0, [0.0, 1.0, self.draws.upto(100) as f64 / 100.0][self.draws.upto(2)]);
                let moves = share != from && self.list.total() > self.view;
                self.list.thumb_drag_to(share);
                let after = self.paint();
                self.scrolled |= moves;
                let edges = self.edges(&after);
                assert!(!moves || (share > 0.0 || edges.0) && (share < 1.0 || edges.1), "a thumb at its end shows the content's");
                self.following = if moves { self.anchored && share > from && edges.1 } else { was };
                if self.draws.one_in(2) {
                    let shown = self.list.thumb().0;
                    assert_eq!(self.list.thumb_release(), (shown, self.list.thumb().0));
                    assert_eq!(now(&mut self.list), after, "letting go moves nothing");
                }
                after
            }
        }
    }

    fn check_revealed(&self, before: &Built, after: &Built, key: u64, align: RevealAlign) {
        let extent = f64::from(self.height(key));
        let Some(row) = after.rows.iter().find(|row| row.key == key).filter(|_| extent > 0.0) else {
            assert!(extent == 0.0, "row {key} does not show");
            return;
        };
        let (start, end) = self.edges(after);
        let align = if extent > self.view { RevealAlign::Start } else { align };
        let room = self.view - extent;
        let off = match align {
            RevealAlign::Start => row.top,
            RevealAlign::Center => row.top - room / 2.0,
            RevealAlign::End => row.top - room,
            _ => {
                let was = before.rows.iter().find(|row| row.key == key).map(|row| row.top);
                match was {
                    Some(was) if was >= 0.0 && was <= room => row.top - was,
                    Some(was) => row.top - if was < 0.0 { 0.0 } else { room },
                    // It was above or below: at the nearer edge.
                    None => row.top.min((row.top - room).abs()),
                }
            }
        };
        assert!(off.abs() < 1e-6 || (start && off < 0.0) || (end && off > 0.0), "row {key} is {off} from {align:?}");
    }
}

#[test]
fn what_is_painted_keeps_the_rules_after_any_operations() {
    let mut held = 0;
    for (seed, anchored, attached) in [(1, false, true), (2, true, true), (3, false, false), (4, true, true), (5, false, true), (6, true, true)] {
        let mut world = World::new(seed, anchored, attached);
        world.splice(0..0, 30);
        let mut before = world.paint();
        for step in 0..1_500 {
            if world.draws.one_in(2) {
                before = world.act(&before);
            } else {
                let old = world.edges(&before);
                // An end of the content that the view meets between two changes moves it too.
                let mut met_end = false;
                let changes: Vec<_> = (0..=world.draws.upto(1))
                    .map(|_| {
                        met_end |= world.list.at_end() || world.list.offset() <= 0.0;
                        world.change(&mut before)
                    })
                    .collect();
                let context = format!("seed {seed}, step {step}, {changes:?}");
                let after = world.paint();
                let (start, end) = world.edges(&after);
                if !world.following && !world.scrolled && attached && !anchored {
                    assert!(start, "it stays at its top: {context}");
                } else if world.following {
                    assert!(end, "the end keeps its place: {context}");
                } else if changes.len() == 2 && changes[0].0.ends_with("grows") && changes[1].0 == "rows are replaced" {
                    // A row that grew pushed those after it down, and may be gone now.
                } else if !(start || end || old == (true, true) || (met_end && changes.len() > 1)) {
                    let area = changes.iter().map(|change| change.1).fold(f64::INFINITY, f64::min);
                    if changes.iter().any(|change| change.0 == "the width changes") {
                        // All rows change: one that was in view keeps its top, or the part of it that is at the view's top.
                        let part = |row: &PlacedRow<u64>| if row.top < 0.0 { row.top / f64::from(row.extent) } else { row.top };
                        let now: HashMap<u64, f64> = after.rows.iter().map(|row| (row.key, part(row))).collect();
                        let shown = before.rows.iter().filter(|row| row.top < area && row.top + f64::from(row.extent) > 0.0);
                        let mut shown = shown.filter_map(|row| Some((part(row), now.get(&row.key)?))).peekable();
                        // It may have been lower than a view that shrank in the same step shows.
                        let none = shown.peek().is_none() || changes.iter().any(|change| change.0 == "the view changes");
                        assert!(none || shown.any(|(old, new)| (new - old).abs() < 1e-6), "no row keeps its place: {context}");
                    } else {
                        let mut moved = moved_rows(&before, &after, 0.0..area);
                        if (old.0 || old.1) && changes.iter().any(|change| change.0 == "the view changes") {
                            // An end of the content moved the rows when the view grew: they go back with it.
                            moved.clear();
                        }
                        let rows = |built: &Built| built.rows.iter().map(|row| (row.key, row.top, row.extent)).collect::<Vec<_>>();
                        assert!(moved.is_empty(), "rows {moved:?} moved: {context}, {:?} to {:?}", rows(&before), rows(&after));
                    }
                    held += 1;
                }
                before = after;
            }
            assert_eq!(world.list.follows_end(), world.following, "seed {seed}, step {step}");
        }
    }
    assert!(held > 1_000, "{held} changes away from the ends");
}

/// There and back again, from any place in the list, also its ends: every row is where it was, to the last bit.
#[test]
fn changes_that_add_up_to_none_leave_every_row_where_it_was() {
    for (seed, anchored) in [(11, false), (12, true)] {
        let mut world = World::new(seed, anchored, true);
        world.splice(0..0, 60);
        let mut before = world.paint();
        for step in 0..400 {
            before = world.act(&before);
            let mut other = world.clone();
            other.width += 1 + step;
            other.list.mark_all_pending();
            other.paint();
            if step % 2 == 0 {
                let view = other.view;
                (0..2).for_each(|nth| {
                    other.view = view * f64::from(2 - nth);
                    other.list.set_view(other.view);
                    other.paint();
                });
            }
            other.width = world.width;
            other.list.mark_all_pending();
            assert_eq!(tops(&other.paint()), tops(&before), "another width and back, seed {seed}, step {step}");
            other.list.mark_all_pending();
            assert_eq!(other.paint(), before, "all measured again, step {step}");

            let mut other = world.clone();
            let at = other.somewhere(&before);
            let count = 1 + other.draws.upto(5);
            other.splice(at..at, count);
            other.paint();
            other.splice(at..at + count, 0);
            assert_eq!(tops(&other.paint()), tops(&before), "rows come and go, seed {seed}, step {step}");
        }
    }
}

#[test]
fn a_share_of_the_bar_means_one_place_whatever_way_the_thumb_came() {
    for seed in 21..61 {
        let mut world = World::new(seed, seed % 2 == 0, true);
        world.splice(0..0, 200);
        world.paint();
        world.list.thumb_press();
        let mut direct = world.clone();
        let size = world.list.thumb().1;
        for _ in 0..30 {
            // The same changes to both, and moves of the thumb in one.
            let share = world.draws.upto(1_000) as f64 / 1_000.0;
            world.list.thumb_drag_to(share);
            assert_eq!(world.list.thumb(), (share, size), "the thumb slips");
            let place = world.list.position();
            let work = direct.list.take_measure_work(8);
            for key in work.keys {
                direct.measure(key, None);
                world.measure(key, None);
            }
            if world.draws.one_in(3) {
                let at = world.draws.upto(world.keys.len() - 4);
                world.draws = Draws(world.draws.0 | 1);
                direct.draws = world.draws.clone();
                world.splice(at..at + 3, 2);
                direct.splice(at..at + 3, 2);
            }
            let settled = world.list.position();
            world.list.thumb_drag_to(share);
            assert_eq!(world.list.position(), settled, "a thumb held still moves the content");
            assert!(place.is_some());
        }
        let mut offset = -1.0;
        for step in 0..=100 {
            let share = f64::from(step) / 100.0;
            let mut other = direct.list.clone();
            other.thumb_drag_to(share);
            world.list.thumb_drag_to(0.5 - share / 2.0);
            world.list.thumb_drag_to(share);
            assert_eq!((world.list.position(), world.list.offset()), (other.position(), other.offset()), "seed {seed}, share {share}");
            assert!(other.offset() >= offset, "the content goes back at {share}");
            offset = other.offset();
        }
        assert!(world.list.at_end());
        world.list.thumb_drag_to(0.0);
        assert_eq!(world.list.offset(), 0.0);
    }
}

/// Rows above that turn out ten times as long, and rows that come and go, while the thumb is held.
#[test]
fn a_held_thumb_comes_back_to_the_place_it_showed_whatever_was_measured_meanwhile() {
    let mut list = ListWindow::new(300.0, Overscan::default());
    list.splice(0..0, guessed(0..1_000));
    list.thumb_press();
    list.thumb_drag_to(0.4);
    let place = list.position().unwrap();
    for key in 0..200 {
        list.set_extent(&key, Measurement::new(400.0, 1));
    }
    list.thumb_drag_to(0.6);
    list.thumb_drag_to(0.4);
    assert_eq!(list.position().unwrap(), place);
    list.splice(700..710, guessed(2_000..2_010));
    list.thumb_drag_to(0.7);
    list.thumb_drag_to(0.4);
    assert_eq!(list.position().unwrap(), place);
}

/// The last rows are ten times as long as guessed: the bar's last part spreads them, and the pointer never leaps past them.
#[test]
fn the_last_part_of_the_bar_reaches_the_end_without_a_leap() {
    let mut list = ListWindow::new(300.0, Overscan::default());
    list.splice(0..0, guessed(0..1_000));
    list.thumb_press();
    for key in 0..1_000 {
        list.set_extent(&key, Measurement::new(if key < 900 { GUESS } else { 400.0 }, 1));
    }
    let offsets: Vec<f64> = (900..=1_000)
        .map(|step| {
            list.thumb_drag_to(f64::from(step) / 1_000.0);
            list.offset()
        })
        .collect();
    let steps: Vec<f64> = offsets.windows(2).map(|pair| pair[1] - pair[0]).collect();
    assert!(steps.iter().all(|&step| step > 0.0 && step < 600.0), "{steps:?}");
    assert!(list.at_end());
}

#[test]
fn only_the_person_reaching_the_end_makes_a_list_follow_it() {
    let new = || {
        let mut list = even(100, 30.0, 500.0);
        list = list.end_anchored();
        list
    };
    let grow = |list: &mut List| {
        let extent = list.extents().extent(99) + 10.0;
        list.set_extent(&99, Measurement::new(extent, 0));
    };
    // The least steps away leave it, although the end is still as good as in view, and stay left as text streams in.
    let mut list = new();
    for _ in 0..100 {
        list.scroll_by(-0.5);
        assert!(!list.follows_end());
        grow(&mut list);
    }
    assert_eq!(top(&now(&mut list), 95), 500.0 - 5.0 * 30.0 + 50.0, "it went the 50 points, and nothing else moved it");
    let mut list = new();
    list.thumb_press();
    for step in 1..=20 {
        list.thumb_drag_to(1.0 - f64::from(step) / 10_000.0);
        assert!(!list.follows_end());
    }
    assert!(!list.at_end());

    // Neither a resize to the end nor content that shrinks to it, nor a reveal there.
    let mut list = new();
    list.scroll_by(-100.0);
    list.set_view(900.0);
    assert!(list.at_end() && !list.follows_end());
    list.set_view(500.0);
    list.splice(96..100, []);
    assert!(list.at_end() && !list.follows_end());
    list.reveal(&95, RevealAlign::End);
    assert!(list.at_end() && !list.follows_end());
    let mut list = new();
    list.reveal(&90, RevealAlign::Start);
    list.set_extent(&99, Measurement::new(300.0, 0));
    assert!(!list.follows_end(), "row 90 was asked for, not the end");

    // Toward the end, exactly to it or past it, does; almost to it does not.
    list.scroll_by(-200.0);
    let left = list.total() - 500.0 - list.offset();
    list.scroll_by(left - 0.25);
    assert!(list.at_end() && !list.follows_end());
    list.scroll_by(0.25);
    assert!(list.follows_end());
    list.stop_following();
    list.set_view(400.0);
    list.set_view(600.0);
    grow(&mut list);
    assert!(!list.follows_end() && !list.at_end(), "it stays stopped");
    let mut plain = even(100, 30.0, 500.0);
    plain.scroll_by(1e9);
    assert!(plain.at_end() && !plain.follows_end(), "a list that is not anchored to its end follows only when told");
}

#[test]
fn a_row_partly_above_the_view_changes_above_what_is_read() {
    let mut after = Vec::new();
    for height in [309.0, 300.0, 291.0, 290.0, 10.0] {
        let mut list = even(10, 300.0, 500.0);
        list.scroll_by(1_190.0);
        list.set_extent(&3, Measurement::new(height, 1));
        after.push(top(&now(&mut list), 4));
    }
    assert_eq!(after, [10.0; 5], "the row being read stays, whether the one above still shows or not");

    // One row fills the view: the same part of it stays, at any height.
    let mut list = even(10, 2_000.0, 500.0);
    list.scroll_by(4_500.0);
    list.set_extent(&2, Measurement::new(3_000.0, 1));
    assert_eq!(tops(&now(&mut list)), [(2, -750.0)]);
    list.set_extent(&2, Measurement::new(2_000.0, 2));
    assert_eq!(tops(&now(&mut list)), [(2, -500.0)]);
    // The caller knows that 100 points came in above what is read, or below it.
    list.set_extent(&2, Measurement::new(2_100.0, 3).keeping(600.0, 700.0));
    assert_eq!(tops(&now(&mut list)), [(2, -600.0)]);
    list.set_extent(&2, Measurement::new(2_200.0, 4).keeping(600.0, 600.0));
    assert_eq!(tops(&now(&mut list)), [(2, -600.0)]);
    list.mark_all_pending();
    list.set_extent(&2, Measurement::new(4_400.0, 5).keeping(650.0, 1_000.0));
    assert_eq!(tops(&now(&mut list)), [(2, -950.0)], "also when it is measured again");

    // Known for a row lower in the view too, but no matter for one out of it.
    let mut list = even(100, 100.0, 500.0);
    list.scroll_by(1_000.0);
    list.set_extent(&12, Measurement::new(150.0, 1).keeping(0.0, 50.0));
    assert_eq!((top(&now(&mut list), 12), top(&now(&mut list), 13)), (150.0, 300.0));
    let before = now(&mut list);
    for out in [3, 40] {
        list.set_extent(&out, Measurement::new(150.0, 1).keeping(0.0, 0.0));
    }
    list.set_extent(&10, Measurement::new(100.0, 1).keeping(f64::NAN, 50.0));
    assert_eq!(tops(&now(&mut list)), tops(&before));

    // Text that streams into the last row, with its top out of view: it grows below what is read.
    let mut list = even(3, 900.0, 500.0);
    list.scroll_by(2_000.0);
    for grown in 1..20 {
        list.set_extent(&2, Measurement::new(900.0 + grown as f32 * 21.7, 0));
        assert_eq!(tops(&now(&mut list)), [(2, -200.0)]);
    }
}

#[test]
fn a_row_with_another_key_or_another_in_its_place_stays_where_it_was() {
    let mut list = even(10, 2_000.0, 500.0);
    list.scroll_by(4_500.0);
    let before = list.position().unwrap();
    assert!(list.rekey(&2, 77) && !list.rekey(&2, 78) && !list.rekey(&77, 3));
    assert_eq!(list.position().unwrap(), SavedPosition { key: 77, ..before });
    assert_eq!((list.index_of(&77), list.index_of(&2), list.key_at(2)), (Some(2), None, Some(&77)));

    // It alone fills the view: the new row is scrolled as far, or as far as it is long.
    let mut short = list.clone();
    list.splice(2..3, [RowEntry::pending(78, GUESS)]);
    assert_eq!(tops(&painted(&mut list, 1_800.0))[0], (78, -500.0));
    short.splice(2..3, [RowEntry::pending(78, GUESS)]);
    let built = painted(&mut short, 300.0);
    assert!(built.rows[0].key == 78 && built.rows[0].top + 300.0 > 0.0 && built.rows[0].top < 0.0, "{:?}", built.rows);
    // With rows in view that stay, they do.
    let mut list = even(100, 100.0, 500.0);
    list.scroll_by(1_050.0);
    list.splice(11..13, exact([(200, 500.0)]));
    assert_eq!(top(&now(&mut list), 13), 250.0);
}

#[test]
fn a_scroll_goes_the_distance_asked_over_rows_longer_than_their_guess() {
    let above = |view: f64| {
        let mut list = ListWindow::new(view, Overscan::default());
        list.splice(0..0, guessed(0..5).chain(exact((5..50).map(|key| (key, 100.0)))));
        list.reveal(&5, RevealAlign::Start);
        assert_eq!(now(&mut list).rows[0].key, 5);
        list
    };
    for view in [100.0, 300.0, 900.0] {
        let mut list = above(view);
        list.scroll_by(-300.0);
        list.scroll_by(-200.0);
        let built = painted(&mut list, 400.0);
        assert_eq!((built.rows[0].key, built.rows[0].top), (3, -300.0), "500 points of true content in a view of {view}");
    }
    // Aimed past the start: it is there once the rows are measured, and a turn back counts from there.
    let mut list = above(300.0);
    list.scroll_by(-1e9);
    list.scroll_by(30.0);
    assert_eq!(tops(&painted(&mut list, 400.0)), [(0, -30.0)]);

    for rows in [20, 3_000] {
        let mut list = ListWindow::new(300.0, Overscan::default());
        list.splice(0..0, guessed(0..rows));
        painted(&mut list, 90.0);
        list.scroll_by(1e9);
        let built = painted(&mut list, 90.0);
        assert_eq!((built.rows.last().unwrap().key, built.rows.last().unwrap().top), (rows - 1, 210.0));
        assert!(list.at_end());
        let before = now(&mut list);
        for no_distance in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            list.scroll_by(no_distance);
        }
        assert_eq!(now(&mut list), before);
    }
}

#[test]
fn paging_back_skips_no_row() {
    let mut list = ListWindow::new(300.0, Overscan::default());
    list.splice(0..0, guessed(0..500));
    list.reveal(&400, RevealAlign::Start);
    let mut first = painted(&mut list, 150.0).rows[0].key;
    for _ in 0..50 {
        list.scroll_by(-300.0);
        let built = painted(&mut list, 150.0);
        assert_eq!(tops(&built), [(first - 2, 0.0), (first - 1, 150.0)]);
        first -= 2;
    }
}

#[test]
fn a_revealed_row_lands_by_its_true_height_in_any_order_of_measuring() {
    let height = |key: u64| 30.0 + (key * 7_919 % 401) as f32;
    let mut draws = Draws(0x5eed_9a7f);
    for case in 0..80 {
        let align = ALIGNS[case % 4];
        let mut list = ListWindow::new(if case % 3 == 0 { 0.0 } else { 600.0 }, Overscan::new(50.0, 50.0));
        list.splice(0..0, guessed(0..1_000));
        if case % 3 == 1 {
            list.reveal(&500, RevealAlign::Center);
        }
        let key = 500 + draws.upto(40) as u64;
        assert!(list.reveal(&key, align) && !list.reveal(&5_000, align));
        list.set_view(600.0);
        let mut landed = Vec::new();
        for reversed in [false, true] {
            let mut list = list.clone();
            let built = loop {
                match list.window() {
                    WindowRows::Ready(built) => break built,
                    WindowRows::NotReady(mut work) => {
                        if reversed {
                            work.keys.reverse();
                        }
                        // One at a time: where it lands must not hang on what was measured first.
                        list.set_extent(&work.keys[0], Measurement::new(height(work.keys[0]), 1));
                    }
                }
            };
            landed.push(top(&built, key));
        }
        let room = 600.0 - f64::from(height(key));
        assert_eq!(landed[0], landed[1], "case {case}");
        match align {
            RevealAlign::Start => assert_eq!(landed[0], 0.0),
            RevealAlign::Center => assert!((landed[0] - room / 2.0).abs() < 1e-6),
            RevealAlign::End => assert_eq!(landed[0], room),
            _ => assert!((0.0..=room).contains(&landed[0]), "it shows wholly: {}", landed[0]),
        }
        // Longer than the view, whatever it was guessed to be: its start.
        list.reveal(&700, align);
        assert_eq!(top(&painted(&mut list, 900.0), 700), 0.0, "{align:?}");
    }
}

#[test]
fn rows_of_no_extent_are_asked_for_again_and_a_list_with_rows_always_shows_something() {
    let mut list = ListWindow::new(300.0, Overscan::default());
    list.splice(0..0, exact((0..50).map(|key| (key, 0.0))));
    assert_eq!(now(&mut list).rows.len(), 1, "a list of folded rows is not empty");
    list.mark_pending(&[7]);
    assert!(matches!(list.window(), WindowRows::NotReady(work) if work.keys == [7]));
    list.mark_all_pending();
    assert_eq!(painted(&mut list, 60.0).rows.len(), 5);
    assert_eq!(list.total(), 3_000.0, "none was left at 0 unasked");

    for guess in [0.0, -5.0, f32::NAN] {
        let mut list = ListWindow::new(300.0, Overscan::default());
        list.splice(0..0, [RowEntry::pending(1, guess)]);
        assert_eq!(list.total(), 1.0, "a guess of {guess} takes room, so the row is measured");
    }
}

#[test]
fn work_starts_at_the_window_leans_the_way_of_the_last_move_and_is_given_once() {
    let moves: [(&str, bool, Change); 6] = [
        ("scroll on", false, |list| list.scroll_by(40.0)),
        ("scroll back", true, |list| list.scroll_by(-40.0)),
        ("drag on", false, |list| list.thumb_drag_to(0.6)),
        ("drag back", true, |list| list.thumb_drag_to(0.4)),
        ("reveal on", false, |list| assert!(list.reveal(&700, RevealAlign::Start))),
        ("reveal back", true, |list| assert!(list.reveal(&300, RevealAlign::Start))),
    ];
    for (name, back, make) in moves {
        let mut list = ListWindow::new(400.0, Overscan::default());
        list.splice(0..0, guessed(0..1_000));
        list.reveal(&500, RevealAlign::Start);
        // Against the way of the move that is looked at.
        list.scroll_by(if back { 8.0 } else { -8.0 });
        make(&mut list);
        let needed = match list.window() {
            WindowRows::NotReady(needed) => needed.keys,
            WindowRows::Ready(_) => Vec::new(),
        };
        let work = list.take_measure_work(needed.len() + 30).keys;
        assert_eq!(work[..needed.len()], needed, "{name}: the window first");
        let (above, below): (Vec<u64>, Vec<u64>) = work[needed.len()..].iter().partition(|&&key| key < needed[0]);
        let (toward, away) = if back { (&above, &below) } else { (&below, &above) };
        assert!(toward.len().abs_diff(20) <= 1 && away.len().abs_diff(10) <= 1, "{name}: {toward:?} and {away:?}");
        assert!(above.is_sorted_by(|a, b| a > b) && below.is_sorted(), "outward from the window");

        assert!(list.take_measure_work(40).keys.iter().all(|key| !work.contains(key)), "no row is given twice");
        list.mark_pending(&work[..1]);
        assert_eq!(list.take_measure_work(1).keys, work[..1], "but for one marked again");
        list.forget_work();
        assert_eq!(list.take_measure_work(needed.len()).keys, needed, "or one whose work was given up");
    }
}

#[test]
fn a_measurement_from_before_a_change_is_refused() {
    let mut list = ListWindow::new(400.0, Overscan::default());
    list.splice(0..0, guessed(0..100));
    let old = list.take_measure_work(20);
    let answer = |list: &mut List, key: u64, epoch: u64| list.set_extent(&key, Measurement::new(70.0, 1).answers(epoch));
    assert_eq!(answer(&mut list, 0, old.epoch), MeasureResult::Set);
    list.mark_pending(&[1]);
    assert_eq!((answer(&mut list, 1, old.epoch), list.stamp(&1)), (MeasureResult::Stale, None));
    assert_eq!(answer(&mut list, 2, old.epoch), MeasureResult::Set, "the others still count");
    // The same key, but another row.
    list.splice(3..4, [RowEntry::pending(3, GUESS)]);
    assert_eq!(answer(&mut list, 3, old.epoch), MeasureResult::Stale);
    let new = list.take_measure_work(2);
    assert_eq!((new.keys, answer(&mut list, 1, new.epoch)), (vec![1, 3], MeasureResult::Set));
    list.mark_all_pending();
    assert_eq!((answer(&mut list, 5, new.epoch), answer(&mut list, 500, new.epoch)), (MeasureResult::Stale, MeasureResult::Missing));
}

#[test]
fn a_pass_measures_no_more_than_its_budget_and_shows_nothing_until_all_is_known() {
    let mut list = ListWindow::new(400.0, Overscan::default());
    list.splice(0..0, guessed(0..10_000));
    list.thumb_drag_to(0.5);
    let (mut measured, mut passes) = (0, 0);
    let built = loop {
        let before = measured;
        let window = list.window_with(3, |_| {
            measured += 1;
            Measurement::new(25.0, 1)
        });
        passes += 1;
        if let WindowRows::Ready(built) = window {
            break built;
        }
        assert_eq!(measured, before + 3);
    };
    assert!(passes > 3 && measured < 40, "{measured} rows in {passes} passes");
    assert!(built.rows.iter().all(|row| row.extent == 25.0));
}

#[test]
fn a_saved_position_is_found_again_before_its_row_is_measured() {
    let mut list = even(100, 3_000.0, 500.0);
    list.scroll_by(151_000.0);
    let saved = list.position().unwrap();
    assert_eq!((saved.key, saved.offset, saved.following), (50, 1_000.0, false));
    let mut other = ListWindow::new(0.0, Overscan::new(100.0, 100.0)).end_anchored();
    other.splice(0..0, guessed(0..100));
    assert!(other.restore(&saved));
    other.set_view(500.0);
    let mut wide = other.clone();
    assert_eq!(tops(&painted(&mut other, 3_000.0))[0], (50, -1_000.0));
    assert_eq!(tops(&painted(&mut wide, 1_500.0))[0], (50, -500.0), "the same part of it at another width");
    assert_eq!(other.position().unwrap(), saved);

    assert!(!other.restore(&SavedPosition::new(777, 0.0, 10.0, false)));
    assert!(other.restore(&SavedPosition::new(777, 0.0, 10.0, true)) && other.follows_end());
    assert!(other.restore(&SavedPosition::new(3, f64::NAN, -1.0, false)));
    assert_eq!(tops(&painted(&mut other, 3_000.0))[1], (3, 0.0));
}

#[test]
fn rows_start_end_and_are_revealed_between_the_insets() {
    let mut list = even(100, 50.0, 500.0);
    list.set_insets(40.0, 60.0);
    assert_eq!(top(&now(&mut list), 0), 40.0);
    list.reveal(&50, RevealAlign::Start);
    assert_eq!((top(&now(&mut list), 50), now(&mut list).rows[0].key), (40.0, 49), "the row under the header is built too");
    list.reveal(&80, RevealAlign::Nearest);
    assert_eq!(top(&now(&mut list), 80), 390.0);
    let before = tops(&now(&mut list));
    list.set_insets(100.0, 0.0);
    assert_eq!(tops(&now(&mut list)), before, "a header that grows covers rows, and moves none");
    list.scroll_by(1e9);
    assert!(list.at_end());
    assert_eq!(top(&now(&mut list), 99), 450.0);
}

#[test]
fn rows_added_at_the_top_show_until_the_person_scrolls() {
    let add = |list: &mut List, key: u64| list.splice(0..0, exact([(key, 50.0)]));
    let mut list = even(100, 50.0, 500.0);
    add(&mut list, 200);
    assert_eq!(tops(&now(&mut list))[0], (200, 0.0));
    list.scroll_by(10.0);
    list.scroll_by(-10.0);
    add(&mut list, 201);
    assert_eq!((tops(&now(&mut list))[0], list.offset()), ((200, 0.0), 50.0));
    let mut list = even(100, 50.0, 500.0).start_attached(false);
    add(&mut list, 200);
    assert_eq!((tops(&now(&mut list))[0], list.offset()), ((0, 0.0), 50.0));
}

#[test]
fn lists_of_few_rows_and_none_have_a_place() {
    let mut list = ListWindow::new(100.0, Overscan::default());
    list.scroll_by(10.0);
    list.thumb_drag_to(0.5);
    list.thumb_release();
    assert!(list.at_end() && list.position().is_none() && now(&mut list).rows.is_empty() && list.take_measure_work(3).keys.is_empty());

    let rows = |given: &[(u64, f32)]| exact(given.iter().copied());
    list.splice(0..0, rows(&[(1, 250.0), (2, 60.0), (3, 300.0)]));
    list.splice(0..1, []);
    assert_eq!(tops(&now(&mut list)), [(2, 0.0), (3, 60.0)]);
    list.reveal(&3, RevealAlign::Start);
    list.splice(1..2, []);
    assert_eq!(tops(&now(&mut list)), [(2, 0.0)], "content shorter than the view is at its top");
    list = list.end_aligned();
    assert_eq!(tops(&now(&mut list)), [(2, 40.0)], "or at its bottom");
    list.splice(0..1, []);
    assert!(list.is_empty() && list.position().is_none());

    // A key is in the list once.
    list.splice(0..0, rows(&[(5, 50.0)]));
    assert_eq!(list.splice(0..0, rows(&[(9, 1.0), (9, 2.0), (5, 3.0)])), 1);
    assert_eq!((list.len(), list.index_of(&9), list.index_of(&5)), (2, Some(0), Some(1)));

    let mut list = even(100, 50.0, 500.0);
    list.thumb_drag_to(0.5);
    let before = now(&mut list);
    list.thumb_drag_to(f64::NAN);
    assert_eq!((now(&mut list), list.thumb().0), (before, 0.5));
}

/// Ten billion points down, where an `f64` no longer tells the starts of rows a point high apart, their places still are
/// exact.
#[test]
fn places_are_exact_however_far_down_the_list() {
    let mut list = ListWindow::new(20.0, Overscan::new(30.0, 30.0));
    list.splice(0..0, exact((0..10_000).map(|key| (key, 1_000_000.1)).chain((10_000..11_000).map(|key| (key, 1.1)))));
    let step = f64::from(1.1_f32);
    for key in 10_100..10_200 {
        list.reveal(&key, RevealAlign::Start);
        let built = now(&mut list);
        assert_eq!((top(&built, key), top(&built, key + 9), top(&built, key - 9)), (0.0, 9.0 * step, -9.0 * step));
    }
}

/// Each operation looks at a small part of a long list, and one after a clone copies a small part.
#[test]
fn an_operation_looks_at_and_copies_a_small_part_of_a_long_list() {
    const ROWS: u64 = 100_000;
    let mut list = ListWindow::new(900.0, Overscan::new(300.0, 300.0));
    list.splice(0..0, guessed(0..ROWS));
    // A long run of folded rows beside the view.
    let folded = ROWS as usize / 2 + 5;
    list.splice(folded..folded + 20_000, exact((ROWS..ROWS + 20_000).map(|key| (key, 0.0))));
    list.reveal(&(ROWS / 2), RevealAlign::Center);
    painted(&mut list, 50.0);
    let changes: [(&str, Change); 15] = [
        ("window over folded rows", |list| assert!(now(list).range.len() > 20_000)),
        ("remove the rows in view", |list| assert_eq!(list.splice(49_990..50_005, []), 0)),
        ("a short scroll", |list| list.scroll_by(-250.0)),
        ("a far scroll", |list| list.scroll_by(1_000_000.0)),
        ("reveal", |list| assert!(list.reveal(&77, RevealAlign::Nearest))),
        ("follow the end", ListWindow::follow_end),
        ("drag", |list| list.thumb_drag_to(0.25)),
        ("release", |list| assert_eq!(list.thumb_release().0, 0.25)),
        ("resize", |list| list.set_view(1_000.0)),
        ("measure above", |list| assert_eq!(list.set_extent(&3, Measurement::new(71.0, 1)), MeasureResult::Set)),
        ("insert", |list| assert_eq!(list.splice(10..10, [RowEntry::pending(ROWS * 2, 9.0)]), 1)),
        ("rename", |list| assert!(list.rekey(&5, ROWS * 3))),
        ("mark", |list| list.mark_pending(&[3])),
        ("take work", |list| assert_eq!(list.take_measure_work(20).keys.len(), 20)),
        ("forget work", ListWindow::forget_work),
    ];
    for (name, change) in changes {
        let old = list.clone();
        list.take_work();
        change(&mut list);
        let (looked_at, written) = (list.take_work(), list.written_since(&old));
        assert!(looked_at.max(written) < ROWS as usize / 20, "{name} looked at {looked_at} rows and wrote {written}");
    }
}

#[test]
fn two_million_rows_scroll_to_any_place() {
    const ROWS: u64 = 2_000_000;
    let mut list = ListWindow::new(900.0, Overscan::new(300.0, 300.0));
    list.splice(0..0, guessed(0..ROWS));
    for (share, new) in [(0.9, ROWS), (0.1, ROWS + 500), (0.5, ROWS + 1_000)] {
        list.thumb_drag_to(share);
        list.thumb_release();
        let before = painted(&mut list, 55.0);
        assert!((list.thumb().0 - share).abs() < 0.01);
        list.splice(0..1_000, guessed(new..new + 500));
        assert!(moved_rows(&before, &painted(&mut list, 55.0), 0.0..900.0).is_empty());
    }
}
