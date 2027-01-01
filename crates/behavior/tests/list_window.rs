//! `ListWindow` by what a person sees: the properties of the painted rows after any operations, with rows whose true
//! heights are far from their guesses, and the cases each rule was made for.

use craft_behavior::testing::moved_rows;
use craft_behavior::{BuiltRows, ListWindow, MeasureResult, Measurement, Overscan, RevealAlign, RowEntry, SavedPosition, WindowRows};
use std::collections::{HashMap, HashSet};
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
    let built = list.window_with(100_000, |_| Measurement::new(height, 1)).ready().unwrap();
    list.painted(&built);
    built
}

fn tops(built: &Built) -> Vec<(u64, f64)> {
    built.rows.iter().map(|row| (row.key, row.top)).collect()
}

fn top(built: &Built, key: u64) -> f64 {
    built.rows.iter().find(|row| row.key == key).unwrap().top
}

/// What shows, without telling the list.
fn now(list: &List) -> Built {
    list.window().ready().unwrap()
}

/// What shows, painted.
fn paint(list: &mut List) -> Built {
    let built = now(list);
    list.painted(&built);
    built
}

fn grow(list: &mut List, key: u64, by: f32) {
    let extent = list.extents().extent(list.index_of(&key).unwrap()) + by;
    assert_eq!(list.set_extent(&key, Measurement::new(extent, 0)), MeasureResult::Set);
}

fn needed(list: &List) -> Vec<u64> {
    match list.window() {
        WindowRows::NotReady { work, .. } => work.keys,
        WindowRows::Ready { .. } => Vec::new(),
    }
}

/// A list with what is true of it: the rows' order and heights, and whether the person's moves let it stay at an end.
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
    insets: (f64, f64),
    anchored: bool,
    /// Whether it stays at its start again when the person comes back to it, and whether it does from the first.
    start_anchored: bool,
    start_attached: bool,
    following: bool,
    at_start: bool,
    /// The rows whose content changed since the last paint, and whether the width did.
    changed: HashSet<u64>,
    new_width: bool,
    /// What was painted since the last move of the person, and the area it was painted in: a new width or view goes back to
    /// one of them.
    painted: Vec<(Built, Range<f64>)>,
    /// The rows that were given before all in view were measured, and the frames painted with them.
    known: usize,
    partial: usize,
    next: u64,
}

impl World {
    fn new(seed: u64, kind: Kind) -> Self {
        let mut draws = Draws(0x5eed_9a7f * seed);
        let overscan = Overscan::new(draws.upto(200) as f64, draws.upto(200) as f64);
        let mut list = ListWindow::new(500.0, overscan);
        list = match kind {
            Kind::Plain => list,
            Kind::Free => list.start_attached(false),
            Kind::Chat => list.end_anchored(),
            Kind::Feed => list.start_anchored(),
        };
        Self {
            draws,
            list,
            keys: Vec::new(),
            grown: HashMap::new(),
            renamed: HashMap::new(),
            width: 1,
            view: 500.0,
            insets: (0.0, 0.0),
            anchored: kind == Kind::Chat,
            start_anchored: kind == Kind::Feed,
            start_attached: kind != Kind::Free,
            following: kind == Kind::Chat,
            at_start: kind != Kind::Chat,
            changed: HashSet::new(),
            new_width: false,
            painted: Vec::new(),
            known: 0,
            partial: 0,
            next: 0,
        }
    }

    /// The part of the view between the insets.
    fn area(&self) -> Range<f64> {
        self.insets.0..self.view - self.insets.1
    }

    fn set_insets(&mut self, before: usize, after: usize) {
        self.insets = (before as f64, after as f64);
        self.list.set_insets(self.insets.0, self.insets.1);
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
    fn paint(&mut self, by_person: bool) -> Built {
        let shown = self.painted.last().is_some_and(|last| !last.0.rows.is_empty());
        let (mut rounds, mut known, mut partial) = (0, Vec::new(), false);
        let (built, ahead) = loop {
            let window = self.list.window();
            assert_eq!(window, self.list.window());
            match window {
                WindowRows::Ready { rows, work } => break (rows, work),
                WindowRows::NotReady { mut work, moved, known: some, gaps, .. } => {
                    assert!(!work.keys.is_empty(), "nothing to measure and nothing to paint");
                    let in_gap = |key: &u64| gaps.iter().any(|gap| self.keys[gap.range.clone()].contains(key));
                    assert!(!some.rows.iter().any(|row| in_gap(&row.key) || work.keys.contains(&row.key)));
                    if let (Some(last), Some(gap)) = (some.rows.last(), gaps.last().filter(|gap| gap.range.start >= some.range.end)) {
                        assert!((gap.top - last.top - f64::from(last.extent)).abs() < 1e-6, "a gap starts where the known rows end");
                    }
                    assert!(by_person || !moved || !shown, "nobody moved it");
                    assert!(!partial || !moved, "the frame with the known rows is what shows");
                    let in_view = self.in_view(&some);
                    if by_person && moved && !in_view.is_empty() && !self.draws.one_in(5) {
                        // They are shown, and the rows out of view change before the next frame.
                        assert!(self.list.painted(&some));
                        (partial, known) = (true, in_view);
                        self.partial += 1;
                        let of_view = gaps.iter().map(|gap| gap.range.start).chain([some.range.start]).min().unwrap();
                        let to_view = gaps.iter().map(|gap| gap.range.end).chain([some.range.end]).max().unwrap();
                        self.change_out_of(of_view..to_view);
                        continue;
                    }
                    known.extend(if partial { in_view } else { tops(&some) });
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
        if self.edges(&built) == (false, false) {
            for (key, top) in known {
                self.known += 1;
                let row = built.rows.iter().find(|row| row.key == key);
                assert!(row.is_none_or(|row| row.top == top), "row {key} was said to be at {top}, and is at {row:?}");
            }
        }
        // The work beside the rows is done before or after they are shown.
        let shown = self.in_view(&built);
        let ahead_first = self.draws.one_in(2);
        if ahead_first {
            ahead.keys.iter().for_each(|&key| self.measure(key, Some(ahead.epoch)));
        }
        assert!(self.list.painted(&built), "it is what shows");
        assert_eq!(self.in_view(&now(&self.list)), shown, "telling that it is painted moves nothing");
        if !ahead_first && self.draws.one_in(2) {
            ahead.keys.iter().for_each(|&key| self.measure(key, Some(ahead.epoch)));
        }
        if self.keys.is_empty() {
            self.following |= self.anchored;
            self.at_start = !self.following;
        } else {
            self.at_start &= self.start_attached || self.start_anchored;
        }
        if by_person {
            self.painted.clear();
        }
        self.painted.push((built.clone(), self.area()));
        (self.changed, self.new_width) = (HashSet::new(), false);
        built
    }

    /// Changes rows before and after those at `view`.
    fn change_out_of(&mut self, view: Range<usize>) {
        if view.end < self.keys.len() {
            let at = view.end + self.draws.upto(self.keys.len() - view.end - 1);
            self.grow(self.keys[at], 3.0);
            self.splice(at..at + 1, 2);
        }
        if view.start > 0 {
            // Mostly next to the view, where rows between it and one that named the position are.
            let at = view.start - 1 - self.draws.upto((view.start - 1).min(3));
            self.grow(self.keys[at], 3.0);
            let removed = self.draws.upto(1);
            self.splice(at..at + removed, 2);
        }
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
            let (starts, ends) = self.reaches(built);
            let bottom = last.top + f64::from(last.extent);
            let area = self.area();
            assert!((starts || first.top <= 0.0) && (ends || bottom >= self.view), "the view is not filled");
            assert!(first.top <= area.start && (bottom >= area.end || (starts && ends && first.top == area.start)), "room past an end");
        }
    }

    /// Whether nothing is before and after the rows built.
    fn reaches(&self, built: &Built) -> (bool, bool) {
        let empty = |keys: &[u64]| keys.iter().all(|&key| self.height(key) == 0.0);
        (empty(&self.keys[..built.range.start]), empty(&self.keys[built.range.end..]))
    }

    /// Whether the content has nothing more before or after the view.
    fn edges(&self, built: &Built) -> (bool, bool) {
        let (starts, ends) = self.reaches(built);
        let bottom = built.rows.last().map_or(0.0, |row| row.top + f64::from(row.extent));
        (starts && built.rows.first().is_none_or(|row| row.top >= self.area().start), ends && bottom <= self.area().end)
    }

    fn fits(&self, built: &Built) -> bool {
        self.edges(built) == (true, true)
    }

    fn in_view(&self, built: &Built) -> Vec<(u64, f64)> {
        built.rows.iter().filter(|row| row.top < self.view && row.top + f64::from(row.extent) > 0.0).map(|row| (row.key, row.top)).collect()
    }

    /// Where the row at `at` lies, by the true heights between it and the rows built.
    fn top_of(&self, built: &Built, at: usize) -> f64 {
        let first = &built.rows[0];
        let from = self.keys.iter().position(|&key| key == first.key).unwrap();
        let between = |rows: Range<usize>| self.keys[rows].iter().map(|&key| f64::from(self.height(key))).sum::<f64>();
        if at < from { first.top - between(at..from) } else { first.top + between(from..at) }
    }

    /// Whether, from `old` in the area `was_in` to `new`, the row that covered most of the area is held as it must be, or the
    /// next one that can be, or an end of the content keeps it from that.
    fn holds(&self, old: &Built, was_in: &Range<f64>, new: &Built) -> Result<(), String> {
        let covers = |top: f64, extent: f32| (top + f64::from(extent)).min(was_in.end) - top.max(was_in.start);
        let mut rows: Vec<_> = old.rows.iter().filter(|row| covers(row.top, row.extent) > 0.0).collect();
        rows.sort_by(|a, b| covers(b.top, b.extent).total_cmp(&covers(a.top, a.extent)));
        let edge = self.area().start;
        for row in rows.into_iter().filter(|_| !new.rows.is_empty()) {
            let Some(at) = self.keys.iter().position(|&key| key == row.key) else { continue };
            let (was, is, into) = (f64::from(row.extent), f64::from(self.height(row.key)), edge - row.top);
            let (least, most) = if into <= 0.0 || !self.new_width {
                // A change of the content is at the row's end.
                if into >= is && into > 0.0 {
                    continue;
                }
                (row.top, row.top)
            } else if into >= was {
                continue;
            } else if !self.changed.contains(&row.key) {
                (edge - into * (is / was) - 1e-6, edge - into * (is / was) + 1e-6)
            } else {
                // How much of the change came before the other width is not known here.
                (edge - was.max(is), edge)
            };
            let (top, (start, end)) = (self.top_of(new, at), self.edges(new));
            let kept = (least..=most).contains(&top) || (start && top <= most) || (end && top >= least);
            return kept.then_some(()).ok_or_else(|| format!("row {} at {} is at {top}, not {least}..={most}", row.key, row.top));
        }
        Ok(())
    }

    /// A position in the list, mostly near the view.
    fn somewhere(&mut self, built: &Built) -> usize {
        let len = self.keys.len();
        if self.draws.one_in(3) { self.draws.upto(len) } else { (built.range.start + self.draws.upto(12)).saturating_sub(3).min(len) }
    }

    /// Rows for the list, measured or not.
    fn entries(&mut self, keys: &[u64]) -> Vec<RowEntry<u64>> {
        let measured = self.draws.one_in(2);
        keys.iter().map(|&key| if measured { RowEntry::exact(key, self.height(key), self.width) } else { RowEntry::pending(key, GUESS) }).collect()
    }

    fn splice(&mut self, range: Range<usize>, count: usize) {
        let new: Vec<u64> = (self.next..self.next + count as u64).collect();
        self.next += count as u64;
        let rows = self.entries(&new);
        assert_eq!(self.list.splice(range.clone(), rows), count);
        self.keys.splice(range, new);
    }

    /// Changes that add up to none.
    fn there_and_back(&mut self, at: usize) -> &'static str {
        let len = self.keys.len();
        let end = if self.draws.one_in(3) { len } else { (at + 1 + self.draws.upto(12)).min(len) };
        let rows = self.keys[at..end].to_vec();
        match self.draws.upto(4) {
            4 => {
                let insets = self.insets;
                self.set_insets(33, 7);
                drop(self.list.window());
                self.set_insets(insets.0 as usize, insets.1 as usize);
                "the insets change and change back"
            }
            0 if at < end => {
                let measured: Vec<u64> = rows.into_iter().filter(|key| self.list.stamp(key).is_some()).collect();
                measured.iter().for_each(|key| assert_eq!(self.list.set_extent(key, Measurement::new(0.0, 0)), MeasureResult::Set));
                drop(self.list.window());
                measured.iter().for_each(|&key| self.measure(key, None));
                "rows fold and unfold"
            }
            1 => {
                let count = self.draws.upto(4);
                let new: Vec<u64> = (0..count as u64).map(|nth| (1 << 40) + nth).collect();
                let entries = self.entries(&new);
                self.list.splice(at..at, entries);
                drop(self.list.window());
                self.list.splice(at..at + count, []);
                "rows come and go"
            }
            _ => {
                self.list.splice(at..end, []);
                drop(self.list.window());
                let entries = self.entries(&rows);
                assert_eq!(self.list.splice(at..at, entries), end - at);
                "rows go and come"
            }
        }
    }

    /// A change that is not the person's.
    fn change(&mut self, before: &mut Built) -> &'static str {
        let at = self.somewhere(before);
        let key = self.keys.get(at).copied();
        let len = self.keys.len();
        drop(self.list.window());
        match self.draws.upto(11) {
            11 => {
                let (before, after) = (self.draws.upto(40), self.draws.upto(40));
                self.set_insets(before, after);
                "the insets change"
            }
            0 => {
                let work = self.list.take_measure_work(20);
                work.keys.iter().for_each(|&key| self.measure(key, Some(work.epoch)));
                "rows ahead are measured"
            }
            1 if key.is_some() => {
                self.grow(key.unwrap(), 0.5);
                "a row grows"
            }
            2 if len > 0 => {
                self.grow(self.keys[len - 1], 13.0);
                "the last row grows"
            }
            3 => {
                // Text that streams in: mostly at the end, with something small after it.
                let at = if self.draws.one_in(2) { len.saturating_sub(2) } else { at };
                if let Some(&key) = self.keys.get(at) {
                    (0..3).for_each(|_| self.grow(key, 21.7));
                }
                "a row streams"
            }
            4 => {
                self.width += 1;
                self.list.mark_all_pending();
                self.new_width = true;
                "the width changes"
            }
            5 => {
                self.view = 100.0 + self.draws.upto(800) as f64;
                self.list.set_view(self.view);
                "the view changes"
            }
            6 if key.is_some() => {
                let near: Vec<u64> = self.keys.iter().skip(at).take(4).copied().collect();
                self.list.mark_pending(&near);
                if self.draws.one_in(2) {
                    let key = near[self.draws.upto(near.len() - 1)];
                    *self.grown.entry(key).or_default() += self.draws.upto(200) as f32;
                    self.changed.insert(key);
                }
                "rows are marked"
            }
            7 if key.is_some() => {
                // The new key is as high as the old one.
                let (old, new) = (key.unwrap(), self.next);
                self.next += 1;
                self.renamed.insert(new, self.renamed.get(&old).copied().unwrap_or(old));
                if let Some(&grown) = self.grown.get(&old) {
                    self.grown.insert(new, grown);
                }
                if self.changed.contains(&old) {
                    self.changed.insert(new);
                }
                assert!(self.list.rekey(&old, new) && !self.list.rekey(&old, new));
                self.keys[at] = new;
                let rows = self.painted.iter_mut().map(|(built, _)| built).chain([before]).flat_map(|built| &mut built.rows);
                rows.filter(|row| row.key == old).for_each(|row| row.key = new);
                "a row gets another key"
            }
            8 | 9 => {
                let end = (at + self.draws.upto(4)).min(len);
                let count = self.draws.upto(if len < 60 { 12 } else { 4 });
                self.splice(at..end, count);
                "rows are replaced"
            }
            _ => self.there_and_back(at),
        }
    }

    fn grow(&mut self, key: u64, least: f32) {
        *self.grown.entry(key).or_default() += least + self.draws.upto(200) as f32;
        self.measure(key, None);
        self.changed.insert(key);
    }

    /// A scroll of the person, painted and checked.
    fn scroll(&mut self, before: &Built) -> Built {
        let (was, was_at_start) = (self.following, self.at_start);
        let far = if self.draws.one_in(4) { 3_000 } else { 200 };
        let deltas: Vec<f64> = (0..=self.draws.upto(2)).map(|_| (self.draws.upto(2 * far) as f64 - far as f64) / 4.0).collect();
        // Several notches in one direction before the next paint, or one.
        let deltas: Vec<f64> = deltas.iter().copied().filter(|delta| delta.signum() == deltas[0].signum() && *delta != 0.0).collect();
        deltas.iter().for_each(|&delta| self.list.scroll_by(delta));
        let (moved, after) = (-deltas.iter().sum::<f64>(), self.paint(true));
        let ((start, end), fits) = (self.edges(&after), self.fits(&after));
        for (key, old) in self.in_view(before) {
            if let Some(&(_, new)) = self.in_view(&after).iter().find(|row| row.0 == key) {
                let went = new - old;
                let at_edge = if moved > 0.0 { start } else { end };
                assert!(went == moved || (at_edge && went * moved >= 0.0 && went.abs() < moved.abs()), "row {key} went {went} of {moved}");
            }
        }
        if moved > 0.0 {
            self.following = was && fits;
            self.at_start = was_at_start || (self.start_anchored && start && !self.following);
        } else if moved < 0.0 {
            self.at_start = was_at_start && fits;
            self.following = was || (self.anchored && end && !self.at_start);
        }
        after
    }

    /// A move of the person, painted and checked.
    fn act(&mut self, before: &Built) -> Built {
        let (was, was_at_start) = (self.following, self.at_start);
        match self.draws.upto(9) {
            0..=5 => self.scroll(before),
            6 if !self.keys.is_empty() => {
                let at = self.somewhere(before).min(self.keys.len() - 1);
                let (key, align) = (self.keys[at], ALIGNS[self.draws.upto(3)]);
                if self.draws.one_in(3) {
                    // Where the row is and where it goes is not known yet, also in a list that stays at an end.
                    let near: Vec<u64> = self.keys[before.range.clone()].iter().copied().filter(|_| self.draws.one_in(2)).collect();
                    self.list.mark_pending(&near);
                }
                assert!(self.list.reveal(&key, align));
                let after = self.paint(true);
                self.check_revealed(before, &after, key, align);
                let stays = self.fits(&after) || (align == RevealAlign::Nearest && self.in_view(before) == self.in_view(&after));
                (self.following, self.at_start) = (was && stays, was_at_start && stays);
                after
            }
            7 => {
                self.list.follow_end();
                (self.following, self.at_start) = (true, false);
                self.paint(true)
            }
            8 => {
                self.list.stop_following();
                self.following = false;
                let after = self.paint(true);
                assert_eq!(self.in_view(before), self.in_view(&after));
                after
            }
            _ => {
                let (from, share) = (self.list.thumb().0, [0.0, 1.0, self.draws.upto(100) as f64 / 100.0][self.draws.upto(2)]);
                let moves = share != from && self.list.total() > self.area().end - self.area().start;
                self.list.thumb_drag_to(share);
                let after = self.paint(true);
                let (edges, fits) = (self.edges(&after), self.fits(&after));
                assert!(!moves || (share > 0.0 || edges.0) && (share < 1.0 || edges.1), "a thumb at its end shows the content's");
                if moves {
                    let (to_start, to_end) = (self.start_anchored && share == 0.0, self.anchored && share == 1.0);
                    self.following = to_end || (was && fits && !to_start);
                    self.at_start = to_start || (was_at_start && fits && !to_end);
                }
                if self.draws.one_in(2) {
                    let shown = self.list.thumb().0;
                    assert_eq!(self.list.thumb_release(), (shown, self.list.thumb().0));
                    assert_eq!(self.in_view(&now(&self.list)), self.in_view(&after), "letting go moves nothing");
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
        let area = self.area();
        let room = area.end - area.start - extent;
        let align = if room < 0.0 { RevealAlign::Start } else { align };
        let top = row.top - area.start;
        let off = match align {
            RevealAlign::Start => top,
            RevealAlign::Center => top - room / 2.0,
            RevealAlign::End => top - room,
            _ => {
                let was = before.rows.iter().find(|row| row.key == key).map(|row| row.top - area.start);
                match was {
                    Some(was) if was >= 0.0 && was <= room => top - was,
                    Some(was) => top - if was < 0.0 { 0.0 } else { room },
                    // It was above or below: at the nearer edge.
                    None => top.min((top - room).abs()),
                }
            }
        };
        assert!(off.abs() < 1e-6 || (start && off < 0.0) || (end && off > 0.0), "row {key} is {off} from {align:?}");
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Plain,
    Free,
    Chat,
    Feed,
}

#[test]
fn what_is_painted_keeps_the_rules_after_any_operations() {
    let (mut held, mut at_ends, mut known, mut partial) = (0, 0, 0, 0);
    for (seed, kind) in [(1, Kind::Plain), (2, Kind::Chat), (3, Kind::Free), (4, Kind::Chat), (5, Kind::Feed), (6, Kind::Feed), (7, Kind::Plain)] {
        let mut world = World::new(seed, kind);
        world.splice(0..0, 30);
        let mut before = world.paint(true);
        for step in 0..1_500 {
            if world.draws.one_in(2) {
                let mut painted = world.painted.clone();
                let after = world.act(&before);
                if world.in_view(&before) == world.in_view(&after) {
                    // It was no move, and a new width can still go back to a paint before it.
                    painted.append(&mut world.painted);
                    world.painted = painted;
                }
                before = after;
            } else {
                let (area, (_, was_at_end)) = (world.area(), world.edges(&before));
                let changes: Vec<_> = (0..=world.draws.upto(2)).map(|_| world.change(&mut before)).collect();
                let context = format!("seed {seed}, step {step}, {changes:?}");
                let seen = world.painted.clone();
                // They count from the last paint.
                let (changed, new_width) = (world.changed.clone(), world.new_width);
                let mixed = new_width && !changed.is_empty();
                let after = world.paint(false);
                (world.changed, world.new_width) = (changed, new_width);
                let (start, end) = world.edges(&after);
                let resized = changes.iter().any(|change| ["the width changes", "the view changes"].contains(change));
                if world.at_start {
                    assert!(start, "it stays at its start: {context}");
                } else if world.following {
                    assert!(end, "the end keeps its place: {context}");
                } else {
                    if !(start || end || mixed || world.area().start != area.start) {
                        let none_moved = |old: &Built, area: &Range<f64>| moved_rows(old, &after, area.clone()).is_empty();
                        // Not from a paint with other insets: that is a change of them together with the extents.
                        let since_before = resized && seen.iter().any(|(old, was_in)| was_in.start != area.start || none_moved(old, was_in));
                        assert!(none_moved(&before, &area) || since_before, "{context}, {:?} to {:?}", tops(&before), tops(&after));
                    }
                    if let Err(moved) = world.holds(&before, &area, &after) {
                        // After another width or view it may be a row held before that.
                        world.new_width = true;
                        let held_before = seen.iter().any(|(old, area)| world.holds(old, area, &after).is_ok());
                        assert!(resized && held_before, "{moved}: {context}, {:?} to {:?}", tops(&before), tops(&after));
                    } else {
                        held += 1;
                        at_ends += usize::from(was_at_end);
                    }
                }
                (world.changed, world.new_width) = (HashSet::new(), false);
                before = after;
            }
            assert_eq!(world.list.follows_end(), world.following, "seed {seed}, step {step}");
        }
        known += world.known;
        partial += world.partial;
    }
    assert!(held > 2_000 && at_ends > 100, "{held} changes away from a kept end, {at_ends} of them at the end");
    assert!(known > 1_000, "{known} rows were known before all were measured");
    assert!(partial > 100, "{partial} frames were painted with some of the rows");
}

/// The app holds any row in view for the person ([`ListWindow::hold`]), which ends following at once, also where nothing comes of
/// it. The row then opens, closes or gets another key, or the rows after it come and go, in one step or many, measured or not,
/// while other rows stream: its top stays where it is on screen, though another row covers more of the view. What a mere press
/// does is in the trials of `RowWindow`.
#[test]
fn a_row_that_is_acted_on_stays_under_the_pointer() {
    let (mut kept, mut smaller, mut shown_again, mut off_end) = (0, 0, 0, 0);
    for (seed, kind) in [(11, Kind::Plain), (12, Kind::Chat), (13, Kind::Free), (14, Kind::Feed), (15, Kind::Chat)] {
        let mut world = World::new(seed, kind);
        world.splice(0..0, 40);
        let mut before = world.paint(true);
        for press in 0..600 {
            for _ in 0..=world.draws.upto(1) {
                before = world.scroll(&before);
            }
            if kind == Kind::Chat && press % 4 == 0 {
                world.list.follow_end();
                (world.following, world.at_start) = (true, false);
                before = world.paint(true);
            }
            let in_view: Vec<_> =
                before.rows.iter().filter(|row| row.top < world.area().end && row.top + f64::from(row.extent) > world.area().start).collect();
            if in_view.is_empty() {
                world.splice(0..0, 20);
                before = world.paint(false);
                continue;
            }
            let row = in_view[world.draws.upto(in_view.len() - 1)];
            smaller += usize::from(in_view.iter().any(|other| other.extent > row.extent));
            let (mut key, mut top, mut extent) = (row.key, row.top, row.extent);
            assert!(world.list.hold(&key));
            // What the app holds is stronger than what comes at the end.
            off_end += usize::from(std::mem::take(&mut world.following));
            assert!(!world.list.follows_end());
            for step in 0..=world.draws.upto(5) {
                let at = world.keys.iter().position(|&row| row == key).unwrap();
                drop(world.list.window());
                let change = if step == 0 { world.draws.upto(2) } else { world.draws.upto(4) };
                match change {
                    0 => {
                        extent = 1.0 + world.draws.upto(900) as f32;
                        *world.grown.entry(key).or_default() += extent - world.height(key);
                        extent = world.height(key);
                        world.measure(key, None);
                    }
                    1 => {
                        let end = (at + 1 + world.draws.upto(6)).min(world.keys.len());
                        let count = world.draws.upto(12);
                        world.splice(at + 1..end, count);
                    }
                    2 => {
                        let new = world.next;
                        world.next += 1;
                        world.renamed.insert(new, world.renamed.get(&key).copied().unwrap_or(key));
                        if let Some(&grown) = world.grown.get(&key) {
                            world.grown.insert(new, grown);
                        }
                        assert!(world.list.rekey(&key, new));
                        (world.keys[at], key) = (new, new);
                    }
                    // Another row streams in the same frame as what the press did.
                    3 => {
                        let other = world.somewhere(&before).min(world.keys.len() - 1);
                        world.grow(world.keys[other], 5.0);
                        extent = world.height(key);
                        world.splice(at + 1..at + 1, 1);
                    }
                    _ => {
                        world.splice(at + 1..at + 1, 3);
                    }
                }
                let after = world.paint(false);
                let now = after.rows.iter().find(|row| row.key == key).map(|row| row.top);
                let (start, end) = world.edges(&after);
                let context = format!("seed {seed}, press {press}, step {step}, change {change}: row {key} went from {top} to {now:?}");
                let area = world.area();
                // What the row's closed form leaves in view of it, or its top where that is nothing.
                let expected = if top + f64::from(extent) <= area.start { area.start } else { top };
                shown_again += usize::from(expected != top);
                if world.at_start {
                    assert!(start, "{context}");
                } else if !(start || end) {
                    assert!(now.is_some_and(|now| (now - expected).abs() < 1e-6), "{context}");
                    kept += 1;
                } else {
                    assert!(now.is_none_or(|now| (now - expected).abs() < 1e-6 || if start { now < expected } else { now > expected }), "{context}");
                }
                before = after;
                let Some(now) = now.filter(|now| *now < area.end) else { break };
                top = now;
            }
            for _ in 0..100 {
                before = world.paint(false);
            }
            assert_eq!(world.list.held_row(), None, "it is done");
        }
    }
    assert!(off_end > 50, "{off_end} presses in a list that followed its end");
    assert!(kept > 2_000 && smaller > 1_000, "{kept} steps kept the row, of {smaller} presses on a row that is not the largest");
    assert!(shown_again > 20, "{shown_again} rows closed above the view");
}

/// A row in a list that follows its end is held where it was painted, also when the list grew before the app said that it is
/// acted on, and it is known where it is while rows after it are not measured. A row out of view ends no following.
#[test]
fn a_row_acted_on_at_the_end_stays_where_it_was_painted() {
    for guess in [1.0, 30.0, 900.0] {
        for is_late in [false, true] {
            let mut list = even(100, 30.0, 500.0).end_anchored();
            let was = top(&paint(&mut list), 95);
            assert!(list.hold(&10) && list.follows_end());
            if is_late {
                grow(&mut list, 99, 70.0);
                list.splice(96..96, [RowEntry::pending(200, guess)]);
                assert!(list.hold(&95));
            } else {
                assert!(list.hold(&95));
                list.splice(96..96, [RowEntry::pending(200, guess)]);
            }
            assert!(!list.follows_end());
            let WindowRows::NotReady { known, .. } = list.window() else { panic!("a row is not measured") };
            assert_eq!(top(&known, 95), was, "guess {guess}, late {is_late}");
            list.set_extent(&200, Measurement::new(700.0, 0));
            assert_eq!(top(&paint(&mut list), 95), was);
            list.scroll_by(1e9);
            assert!(list.follows_end());
        }
    }
}

/// Rows that keep coming after the row acted on, as from a server, keep it held as long as they do, and a hold that its row
/// left view with is over: it does not come back with the row.
#[test]
fn rows_that_come_after_a_row_keep_it_held_until_it_is_out_of_view() {
    let mut list = ListWindow::new(500.0, Overscan::new(0.0, 0.0)).start_attached(false);
    list.splice(0..0, (0..60).map(|key| RowEntry::exact(key, if key % 2 == 0 { 30.0 } else { 300.0 }, 1)));
    list.reveal(&20, RevealAlign::Start);
    paint(&mut list);
    assert!(list.hold(&20));
    for step in 0..12 {
        for _ in 0..20 {
            paint(&mut list);
        }
        // It is the splice alone that says so.
        list.splice(21..21, exact([(1_000 + step, 15.0)]));
        let shown = paint(&mut list);
        assert_eq!((list.held_row(), top(&shown, 20)), (Some(&20), 0.0), "step {step}");
    }

    // The row closes to nothing: it is out of view, and no row is held for the person.
    list.set_extent(&20, Measurement::new(0.0, 2));
    paint(&mut list);
    assert_eq!(list.held_row(), None);
}

/// The hold ends when the person scrolls, when nothing comes of the press, and when the row goes out of view, so later
/// changes hold the row that covers most of the view.
#[test]
fn the_hold_on_a_row_ends() {
    let ends: [(&str, Change); 5] = [
        ("another width", |list| list.mark_all_pending()),
        ("a scroll", |list| list.scroll_by(1.0)),
        ("a reveal", |list| assert!(list.reveal(&30, RevealAlign::Center))),
        ("other content", |list| list.reset()),
        ("paints without a change", |list| {
            for _ in 0..100 {
                let built = now(list);
                assert!(list.painted(&built));
            }
        }),
    ];
    for (what, end) in ends {
        let mut list = ListWindow::new(500.0, Overscan::new(0.0, 0.0)).start_attached(false);
        list.splice(0..0, (0..60).map(|key| RowEntry::exact(key, if key % 2 == 0 { 30.0 } else { 300.0 }, 1)));
        assert!(list.reveal(&20, RevealAlign::Start));
        let built = now(&list);
        assert!(list.painted(&built) && list.hold(&20) && !list.hold(&1_000));
        assert_eq!(list.held_row(), Some(&20));
        end(&mut list);
        assert_eq!(list.held_row(), None, "{what}");
    }
}

/// There and back again, from any place in the list, also its ends: every row is where it was, to the last bit.
#[test]
fn changes_that_add_up_to_none_leave_every_row_where_it_was() {
    for (seed, kind) in [(11, Kind::Free), (12, Kind::Chat), (13, Kind::Feed)] {
        let mut world = World::new(seed, kind);
        world.splice(0..0, 60);
        world.set_insets(20, 0);
        let mut before = world.paint(true);
        for step in 0..500 {
            before = world.act(&before);
            let shown = world.in_view(&before);
            // Over several paints.
            let mut other = world.clone();
            other.width += 1 + step;
            other.list.mark_all_pending();
            other.paint(false);
            if step % 2 == 0 {
                let view = other.view;
                (0..2).for_each(|nth| {
                    other.view = view * f64::from(2 - nth);
                    other.list.set_view(other.view);
                    other.paint(false);
                });
            }
            other.width = world.width;
            other.list.mark_all_pending();
            let back = other.paint(false);
            assert_eq!(other.in_view(&back), shown, "another width and back, seed {seed}, step {step}");
            other.list.mark_all_pending();
            let back = other.paint(false);
            assert_eq!(other.in_view(&back), shown, "all measured again, step {step}");

            // Within one.
            let mut other = world.clone();
            let changes: Vec<_> = (0..3)
                .map(|_| {
                    let at = other.somewhere(&before);
                    other.there_and_back(at)
                })
                .collect();
            let back = other.paint(false);
            assert_eq!(other.in_view(&back), shown, "{changes:?}, seed {seed}, step {step}");
        }
    }
}

#[test]
fn a_share_of_the_bar_is_one_place_whatever_way_the_thumb_came() {
    for seed in 21..61 {
        let mut world = World::new(seed, if seed % 2 == 0 { Kind::Chat } else { Kind::Free });
        world.splice(0..0, 200);
        world.paint(true);
        world.list.thumb_press();
        let size = world.list.thumb().1;
        for _ in 0..30 {
            let share = world.draws.upto(1_000) as f64 / 1_000.0;
            world.list.thumb_drag_to(share);
            assert_eq!(world.list.thumb(), (share, size), "the thumb slips");
            let mut before = world.paint(true);
            world.change(&mut before);
            world.paint(false);
            let settled = world.list.position();
            world.list.thumb_drag_to(share);
            assert_eq!(world.list.position(), settled, "a thumb held still moves the content");
        }
        // From here on the list does not change.
        let mut offset = -1.0;
        for step in 0..=100 {
            let share = f64::from(step) / 100.0;
            let (mut direct, mut other) = (world.list.clone(), world.list.clone());
            direct.thumb_drag_to(share);
            other.thumb_drag_to(0.5 - share / 2.0);
            other.thumb_drag_to(world.draws.upto(100) as f64 / 100.0);
            other.thumb_drag_to(share);
            if share != world.list.thumb().0 {
                assert_eq!((direct.position(), direct.offset()), (other.position(), other.offset()), "seed {seed}, share {share}");
            }
            assert!(other.offset() >= offset - 1e-3, "the content goes back at {share}");
            offset = other.offset();
        }
        world.list.thumb_drag_to(0.5);
        world.list.thumb_drag_to(1.0);
        assert!(world.list.at_end());
        world.list.thumb_drag_to(0.0);
        assert_eq!(world.list.offset(), 0.0);
    }
}

/// Rows above that turn out ten times as long, and rows that are replaced, while the thumb is held.
#[test]
fn a_held_thumb_comes_back_to_the_place_it_showed_whatever_was_measured_meanwhile() {
    let mut list = ListWindow::new(300.0, Overscan::default());
    list.splice(0..0, guessed(0..1_000));
    list.thumb_press();
    list.thumb_drag_to(0.4);
    let place = list.position().unwrap();
    let is_back = |list: &List| {
        let back = list.position().unwrap();
        back.key == place.key && (back.offset - place.offset).abs() < 0.01
    };
    for key in 0..200 {
        list.set_extent(&key, Measurement::new(400.0, 1));
    }
    list.thumb_drag_to(0.6);
    assert!((580..620).contains(&list.position().unwrap().key), "the scale is that of the press");
    list.thumb_drag_to(0.4);
    assert!(is_back(&list));
    for key in 450..500 {
        list.set_extent(&key, Measurement::new(1_000.0, 1));
    }
    list.thumb_drag_to(0.6);
    assert!((580..620).contains(&list.position().unwrap().key), "also where rows on the way turned out long");
    list.thumb_drag_to(0.4);
    assert!(is_back(&list));
    list.splice(700..710, guessed(2_000..2_010));
    list.thumb_drag_to(0.7);
    list.thumb_drag_to(0.4);
    assert!(is_back(&list));
}

/// The last rows are ten times as long as guessed, or all half as long: the bar's last part spreads what there is, and the
/// pointer neither leaps past it nor goes on where nothing is left.
#[test]
fn every_part_of_the_bar_moves_the_content_and_none_leaps() {
    let mut list = ListWindow::new(300.0, Overscan::default());
    list.splice(0..0, guessed(0..1_000));
    list.thumb_press();
    for key in 0..1_000 {
        list.set_extent(&key, Measurement::new(if key < 900 { GUESS } else { 400.0 }, 1));
    }
    let mut short = ListWindow::new(500.0, Overscan::default()).end_anchored();
    short.splice(0..0, guessed(0..30));
    short.reveal(&0, RevealAlign::Start);
    short.thumb_press();
    for key in 0..30 {
        short.set_extent(&key, Measurement::new(20.0, 1));
    }
    let sweeps: [(&mut List, u32, f64); 2] = [(&mut list, 900, 600.0), (&mut short, 1, 1.0)];
    for (list, from, most) in sweeps {
        let offsets: Vec<f64> = (from..=1_000)
            .map(|step| {
                list.thumb_drag_to(f64::from(step) / 1_000.0);
                assert!(!list.follows_end() || step == 1_000, "it follows before the thumb is at the end");
                list.offset()
            })
            .collect();
        assert!(offsets.windows(2).all(|pair| pair[1] > pair[0] && pair[1] - pair[0] < most), "{offsets:?}");
        assert!(list.at_end());
    }
    assert!(short.follows_end());
}

#[test]
fn a_small_move_of_the_thumb_is_a_small_move_after_rows_came_during_the_hold() {
    let changes: [(&str, Change); 5] = [
        ("append", |list| assert_eq!(list.splice(1_000..1_000, guessed(5_000..6_000)), 1_000)),
        ("prepend", |list| assert_eq!(list.splice(0..0, guessed(5_000..6_000)), 1_000)),
        ("insert", |list| assert_eq!(list.splice(300..300, guessed(5_000..6_000)), 1_000)),
        ("remove", |list| assert_eq!(list.splice(100..400, []), 0)),
        ("the last row grows", |list| grow(list, 999, 3_960.0)),
    ];
    for (name, change) in changes {
        for share in [0.02, 0.5, 0.95, 0.99, 0.995] {
            for step in [-0.0005, 0.0005] {
                let mut list = ListWindow::new(500.0, Overscan::default());
                list.splice(0..0, exact((0..1_000).map(|key| (key, if key == 999 { 1_000.0 } else { 40.0 }))));
                list.thumb_drag_to(share);
                let before = paint(&mut list);
                change(&mut list);
                let after = painted(&mut list, 40.0);
                assert_eq!(moved_rows(&before, &after, 0.0..500.0), Vec::<u64>::new(), "{name} at {share}");
                let offset = list.offset();
                list.thumb_drag_to(share + step);
                let went = list.offset() - offset;
                // As much of the rest of the content as of the rest of the bar, within a little.
                let rest = if step < 0.0 { offset / share } else { (list.total() - 500.0 - offset) / (1.0 - share) };
                assert!(went * step > 0.0 && went.abs() < rest * step.abs() * 5.0, "{name} at {share} by {step}: {went}");
                assert!(went.abs() < 5_000.0, "{name} at {share} by {step}: {went}");
                for end in [0.0, 1.0] {
                    list.thumb_drag_to(end);
                    assert_eq!(list.offset(), end * (list.total() - 500.0), "{name}: the ends are the content's");
                }
            }
        }
    }
}

/// The least move of the thumb after a row of four points came above: not back by them.
#[test]
fn a_thumb_does_not_make_up_for_a_small_change_either() {
    let mut list = even(100, 40.0, 400.0);
    list.thumb_drag_to(0.5);
    paint(&mut list);
    list.splice(0..0, exact([(200, 4.0)]));
    let before = list.offset();
    list.thumb_drag_to(0.500_01);
    let went = list.offset() - before;
    assert!(went > 0.0 && went < 0.1, "it went {went}");
}

#[test]
fn only_the_person_reaching_the_end_makes_a_list_follow_it() {
    let new = || even(100, 30.0, 500.0).end_anchored();
    // The least steps away leave it, although the end is still as good as in view, and stay left as text streams in.
    let mut list = new();
    for _ in 0..100 {
        list.scroll_by(-0.5);
        assert!(!list.follows_end());
        grow(&mut list, 99, 10.0);
    }
    assert_eq!(top(&now(&list), 95), 500.0 - 5.0 * 30.0 + 50.0, "it went the 50 points, and nothing else moved it");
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
    paint(&mut list);
    assert!(list.at_end() && !list.follows_end());
    list.set_view(500.0);
    list.splice(96..100, []);
    paint(&mut list);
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
    paint(&mut list);
    grow(&mut list, 99, 10.0);
    assert!(!list.follows_end() && !list.at_end(), "it stays stopped");
    let mut plain = even(100, 30.0, 500.0);
    plain.scroll_by(1e9);
    assert!(plain.at_end() && !plain.follows_end(), "a list that is not anchored to its end follows only when told");
}

#[test]
fn a_list_stays_at_its_end_while_all_of_it_shows_and_starts_anew_when_empty() {
    // A chat of three rows: nothing moves, so nothing ends the following.
    let mut chat = even(3, 50.0, 500.0).end_anchored();
    chat.reveal(&0, RevealAlign::Start);
    chat.scroll_by(-30.0);
    assert!(chat.follows_end());
    chat.splice(3..3, exact([(3, 900.0)]));
    assert!(chat.at_end());

    // Emptied after the person left the end.
    chat.scroll_by(-200.0);
    assert!(!chat.follows_end());
    chat.splice(0..4, []);
    paint(&mut chat);
    chat.splice(0..0, exact((10..40).map(|key| (key, 50.0))));
    assert!(chat.follows_end() && chat.at_end());

    // The newest first: left, and come back to.
    let mut feed = even(100, 50.0, 500.0).start_anchored();
    let add = |list: &mut List, key: u64| {
        list.splice(0..0, exact([(key, 50.0)]));
        paint(list).rows[0].clone()
    };
    assert_eq!(add(&mut feed, 200).key, 200);
    feed.scroll_by(60.0);
    let seen = paint(&mut feed);
    assert_eq!(add(&mut feed, 201), seen.rows[0]);
    feed.scroll_by(-109.0);
    assert_eq!(add(&mut feed, 202).top, -1.0, "almost at the start is not at it");
    feed.scroll_by(-1e9);
    assert_eq!(add(&mut feed, 203).key, 203);
    feed.thumb_drag_to(0.5);
    feed.thumb_drag_to(0.0);
    assert_eq!(add(&mut feed, 204).key, 204);
}

#[test]
fn text_that_streams_into_a_row_in_view_moves_nothing_above_it() {
    // A long answer with something small after it, left by a little.
    let mut chat = ListWindow::new(500.0, Overscan::default()).end_anchored();
    chat.splice(0..0, exact([(0, 300.0), (1, 2_000.0), (2, 30.0)]));
    chat.scroll_by(-20.0);
    let before = paint(&mut chat);
    for _ in 0..50 {
        grow(&mut chat, 1, 20.0);
        assert_eq!(top(&paint(&mut chat), 1), top(&before, 1));
    }
    // It fills the view, and is not the last; or it is.
    for rows in [2, 5] {
        let mut list = even(rows, 1_000.0, 500.0);
        list.scroll_by(1_300.0);
        paint(&mut list);
        for _ in 0..50 {
            grow(&mut list, 1, 6.5);
            assert_eq!(tops(&paint(&mut list)), [(1, -300.0)]);
        }
    }
}

/// The view moves between two rows and back while text streams into a row the caller marks for each token.
#[test]
fn a_row_marked_for_its_content_keeps_its_top_and_one_at_another_width_its_fraction() {
    let new = || {
        let mut list = even(5, 1_000.0, 500.0);
        list.scroll_by(1_300.0);
        paint(&mut list);
        list
    };
    let mut list = new();
    for nth in 1..=50 {
        list.mark_pending(&[1]);
        list.set_extent(&1, Measurement::new(1_000.0 + 20.0 * nth as f32, nth));
        assert_eq!(tops(&paint(&mut list)), [(1, -300.0)]);
    }
    // Given again with a guess, and measured then; or measured before.
    list.splice(1..2, [RowEntry::pending(1, GUESS)]);
    assert_eq!(tops(&painted(&mut list, 3_000.0)), [(1, -300.0)]);
    list.splice(1..2, exact([(1, 5_000.0)]));
    assert_eq!(tops(&paint(&mut list)), [(1, -300.0)]);

    // At another width, then in a view of another length, and then with more text.
    let mut list = new();
    list.mark_all_pending();
    assert_eq!(tops(&painted(&mut list, 2_000.0)), [(1, -600.0)]);
    list.set_view(400.0);
    grow(&mut list, 1, 100.0);
    assert_eq!(tops(&paint(&mut list)), [(1, -600.0)]);

    // Folded to nothing at that width, and unfolded before a paint.
    let mut list = new();
    list.mark_all_pending();
    list.set_extent(&1, Measurement::new(0.0, 1));
    list.set_extent(&1, Measurement::new(2_000.0, 1));
    assert_eq!(tops(&painted(&mut list, 2_000.0)), [(1, -600.0)]);

    // Marked both ways before it is measured: the width counts, in either order.
    for content_first in [true, false] {
        let mut list = new();
        if content_first {
            list.mark_pending(&[1]);
        }
        list.mark_all_pending();
        if !content_first {
            list.mark_pending(&[1]);
        }
        assert_eq!(tops(&painted(&mut list, 2_000.0)), [(1, -600.0)]);
    }
}

#[test]
fn rows_that_can_stay_do_when_the_held_one_folds_out_of_the_view() {
    let new = || {
        let mut list = ListWindow::new(500.0, Overscan::default());
        list.splice(0..0, exact([(0, 900.0), (1, 2_000.0), (2, 100.0), (3, 100.0), (4, 100.0), (5, 900.0)]));
        list.scroll_by(900.0 + 1_740.0);
        assert_eq!(tops(&paint(&mut list)), [(1, -1_740.0), (2, 260.0), (3, 360.0), (4, 460.0)]);
        list
    };
    for folded in [40.0, 0.0] {
        let mut list = new();
        let before = now(&list);
        assert_eq!(list.set_extent(&1, Measurement::new(folded, 1)), MeasureResult::Set);
        let after = now(&list);
        assert_eq!((top(&after, 2), top(&after, 3), top(&after, 4)), (260.0, 360.0, 460.0));
        assert_eq!(moved_rows(&before, &after, 0.0..500.0), Vec::<u64>::new());
        // It unfolds before a paint, also when that is known only once it is measured again.
        let mut marked = list.clone();
        list.set_extent(&1, Measurement::new(2_000.0, 1));
        assert_eq!(tops(&now(&list)), tops(&before));
        marked.mark_pending(&[1]);
        // Rows that came after it while it was folded do not hide that it must be.
        let mut apart = marked.clone();
        assert_eq!(tops(&painted(&mut marked, 2_000.0)), tops(&before));
        apart.splice(2..2, exact((100..110).map(|key| (key, 100.0))));
        assert_eq!(top(&painted(&mut apart, 2_000.0), 1), -1_740.0);
    }
    // The row held was replaced before, and rows came above it: the one in its place stays.
    let mut list = ListWindow::new(500.0, Overscan::default());
    list.splice(0..0, exact([(0, 900.0), (1, 2_000.0), (2, 350.0), (3, 900.0)]));
    list.scroll_by(900.0 + 1_850.0);
    assert_eq!(tops(&paint(&mut list)), [(1, -1_850.0), (2, 150.0)]);
    list.splice(2..3, exact([(20, 350.0)]));
    list.splice(0..0, exact((100..110).map(|key| (key, 70.0))));
    list.set_extent(&1, Measurement::new(40.0, 1));
    assert_eq!(top(&now(&list), 20), 150.0);
    // A row under the header goes with the held one, which keeps its fraction at another width.
    let mut list = even(9, 100.0, 500.0);
    list.splice(4..5, exact([(40, 900.0)]));
    list.set_insets(50.0, 0.0);
    list.scroll_by(420.0);
    let before = paint(&mut list);
    list.mark_all_pending();
    for (key, extent) in [(3, 100.0), (40, 1_800.0)] {
        list.set_extent(&key, Measurement::new(extent, 1));
    }
    assert_eq!((top(&before, 3), top(&now(&list), 3)), (-70.0, -90.0));
    assert_eq!(moved_rows(&before, &now(&list), 50.0..500.0), Vec::<u64>::new());
    // One that starts in view folds upward, or is past the end of a view that shrinks: the check finds nothing wrong.
    let changes: [Change; 2] = [
        |list| assert_eq!(list.set_extent(&3, Measurement::new(0.0, 1)), MeasureResult::Set),
        |list| {
            list.set_view(150.0);
            for key in 0..6 {
                list.set_extent(&key, Measurement::new(130.0, 1));
            }
        },
    ];
    for change in changes {
        let mut list = ListWindow::new(500.0, Overscan::default());
        list.splice(0..0, exact([(0, 900.0), (1, 100.0), (2, 100.0), (3, 250.0), (4, 100.0), (5, 900.0)]));
        list.scroll_by(900.0);
        let before = paint(&mut list);
        change(&mut list);
        assert_ne!(tops(&now(&list)), tops(&before));
        assert_eq!(moved_rows(&before, &now(&list), 0.0..500.0), Vec::<u64>::new());
    }
}

/// A header that grows covers rows and moves none, also while the rows are measured for a new width.
#[test]
fn insets_and_a_new_width_in_one_pass_give_the_same_places_in_either_order() {
    for (from, to) in [(40.0, 80.0), (80.0, 40.0), (0.0, 300.0)] {
        let places = [true, false].map(|insets_first| {
            let mut list = even(20, 170.0, 500.0);
            list.set_insets(from, 10.0);
            list.scroll_by(1_000.0);
            paint(&mut list);
            if insets_first {
                list.set_insets(to, 10.0);
            }
            list.mark_all_pending();
            list.set_insets(to, 10.0);
            tops(&painted(&mut list, 230.0))
        });
        assert_eq!(places[0], places[1], "{from} to {to}");
    }
    let mut list = even(20, 170.0, 500.0);
    list.set_insets(40.0, 0.0);
    list.scroll_by(1_000.0);
    let before = paint(&mut list);
    list.mark_all_pending();
    list.set_insets(80.0, 0.0);
    assert_eq!(tops(&painted(&mut list, 170.0)), tops(&before));
}

#[test]
fn a_far_scroll_counts_a_row_that_was_measured_often_once() {
    let mut list = ListWindow::new(500.0, Overscan::default());
    list.splice(0..0, exact((0..500).map(|key| (key, 100.0))).into_iter().chain(guessed(500..5_000)));
    list.reveal(&490, RevealAlign::Start);
    paint(&mut list);
    for nth in 1..=2_000 {
        list.set_extent(&1, Measurement::new(100.0 + nth as f32, nth));
    }
    // Rows that are gone do not count, and one that comes back does so once.
    for _ in 0..50 {
        list.splice(2..3, exact([(2, 3_000.0)]));
    }
    list.splice(1..3, []);
    list.scroll_by(60_000.0);
    let key = painted(&mut list, 100.0).rows[0].key;
    assert!((1_080..1_100).contains(&key), "it is at row {key}, 600 rows on from 490");
}

#[test]
fn a_row_measured_at_another_width_shows_the_same_part_of_it() {
    let resizes: [Change; 3] = [
        |list| list.mark_all_pending(),
        |list| {
            list.mark_all_pending();
            list.set_view(300.0);
        },
        |list| {
            list.set_view(300.0);
            list.mark_all_pending();
        },
    ];
    for resize in resizes {
        let mut list = ListWindow::new(500.0, Overscan::default());
        list.splice(0..0, exact([(0, 1_000.0), (1, 530.0), (2, 400.0), (3, 400.0)]));
        list.scroll_by(1_050.0);
        assert_eq!(tops(&paint(&mut list)), [(1, -50.0), (2, 480.0)]);
        resize(&mut list);
        let built = list.window_with(9, |&key| Measurement::new(if key == 1 { 900.0 } else { 700.0 }, 1)).ready().unwrap();
        assert!((built.rows[0].top / 900.0 + 50.0 / 530.0).abs() < 1e-6, "{:?}", tops(&built));
    }
}

#[test]
fn a_row_partly_above_the_view_changes_above_what_is_read() {
    let mut after = Vec::new();
    for height in [309.0, 300.0, 291.0, 290.0, 10.0] {
        let mut list = even(10, 300.0, 500.0);
        list.scroll_by(1_190.0);
        list.set_extent(&3, Measurement::new(height, 1));
        after.push(top(&now(&list), 4));
    }
    assert_eq!(after, [10.0; 5], "the row being read stays, whether the one above still shows or not");
    // Of two that cover as much the first is held.
    let mut list = even(10, 300.0, 400.0);
    list.scroll_by(1_000.0);
    paint(&mut list);
    grow(&mut list, 3, 10.0);
    assert_eq!(tops(&now(&list)), [(3, -100.0), (4, 210.0)]);

    // The caller knows that 100 points came in above what is read, or below it.
    let mut list = even(10, 2_000.0, 500.0);
    list.scroll_by(4_500.0);
    list.set_extent(&2, Measurement::new(2_100.0, 3).keeping(600.0, 700.0));
    assert_eq!(tops(&paint(&mut list)), [(2, -600.0)]);
    list.set_extent(&2, Measurement::new(2_200.0, 4).keeping(600.0, 600.0));
    assert_eq!(tops(&paint(&mut list)), [(2, -600.0)]);
    list.mark_all_pending();
    list.set_extent(&2, Measurement::new(4_400.0, 5).keeping(650.0, 1_000.0));
    assert_eq!(tops(&paint(&mut list)), [(2, -950.0)], "also when it is measured again");

    // From then on the row that now covers most of the view is held, not the one from before the view grew.
    for measured in [Measurement::new(600.0, 1), Measurement::new(600.0, 1).keeping(0.0, 0.0)] {
        let mut list = even(10, 300.0, 500.0);
        list.reveal(&3, RevealAlign::Start);
        paint(&mut list);
        list.set_view(900.0);
        paint(&mut list);
        list.set_extent(&4, measured);
        assert_eq!(top(&paint(&mut list), 4), 300.0);
        list.mark_all_pending();
        assert_eq!(top(&painted(&mut list, 150.0), 4), 300.0);
    }

    // So it is after rows in view were replaced.
    let mut list = even(10, 300.0, 500.0);
    list.reveal(&3, RevealAlign::Start);
    paint(&mut list);
    list.set_view(900.0);
    paint(&mut list);
    list.splice(5..7, exact([(50, 600.0)]));
    list.splice(4..5, exact([(40, 590.0)]));
    paint(&mut list);
    list.mark_all_pending();
    assert_eq!(top(&painted(&mut list, 150.0), 40), 300.0);

    // Known while a scroll is on its way.
    let mut list = ListWindow::new(300.0, Overscan::default());
    list.splice(0..0, guessed(0..5).chain(exact((5..55).map(|key| (key, 100.0)))));
    list.reveal(&5, RevealAlign::Start);
    paint(&mut list);
    list.scroll_by(-150.0);
    list.set_extent(&6, Measurement::new(130.0, 1).keeping(0.0, 0.0));
    assert_eq!(top(&painted(&mut list, 200.0), 5), 150.0, "it goes the way once");

    // Known for a row that is not the held one too, but no matter for one out of view.
    let mut list = even(100, 100.0, 500.0);
    list.scroll_by(1_000.0);
    list.set_extent(&12, Measurement::new(150.0, 1).keeping(0.0, 50.0));
    let before = paint(&mut list);
    assert_eq!((top(&before, 12), top(&before, 13)), (150.0, 300.0));
    for out in [3, 40] {
        list.set_extent(&out, Measurement::new(150.0, 1).keeping(0.0, 0.0));
    }
    list.set_extent(&10, Measurement::new(100.0, 1).keeping(f64::NAN, 50.0));
    assert_eq!(tops(&now(&list)), tops(&before));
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
    assert_eq!(top(&now(&list), 13), 250.0);
}

#[test]
fn rows_in_place_of_a_long_one_are_scrolled_as_far_as_it_was() {
    let new = || {
        let mut list = even(10, 2_000.0, 500.0);
        list.scroll_by(5_500.0);
        paint(&mut list);
        list
    };
    let halves = || exact([(50, 1_000.0), (51, 1_000.0)]);
    let mut list = new();
    list.splice(2..3, halves());
    assert_eq!(tops(&now(&list)), [(51, -500.0)]);
    // As well removed first, with other changes before and after, or grown before.
    let mut list = new();
    grow(&mut list, 2, 300.0);
    list.splice(2..3, []);
    list.splice(0..1, []);
    list.splice(0..0, exact([(60, 10.0), (61, 10.0)]));
    list.splice(3..3, halves());
    assert_eq!(tops(&now(&list)), [(51, -500.0)]);
    // The first of them and the row before replaced again.
    let mut list = new();
    list.splice(2..3, halves());
    list.splice(1..3, exact([(70, 3_000.0)]));
    assert_eq!(tops(&now(&list)), [(51, -500.0)]);
    // With the rows around it: those before it count too.
    let mut list = new();
    list.splice(1..4, exact((50..56).map(|key| (key, 1_000.0))));
    assert_eq!(tops(&now(&list)), [(53, -500.0)]);
    // Many of unknown length: about there, without measuring all before it.
    let mut list = ListWindow::new(500.0, Overscan::default());
    list.splice(0..0, exact((0..1_000).map(|key| (key, 100.0))));
    list.scroll_by(50_000.0);
    paint(&mut list);
    list.splice(0..1_000, guessed(2_000..4_000));
    assert!(needed(&list).len() < 100);
    assert!((2_450..2_550).contains(&painted(&mut list, 100.0).rows[0].key));
    // None in their place: the next row.
    let mut list = new();
    list.splice(2..3, []);
    assert_eq!(tops(&now(&list)), [(3, 0.0)]);

    // A row that grew and pushed the next one down is gone before that was painted.
    let mut list = even(100, 200.0, 500.0);
    list.scroll_by(1_000.0);
    let before = paint(&mut list);
    grow(&mut list, 5, 125.0);
    list.splice(5..6, []);
    assert_eq!(top(&now(&list), 6), top(&before, 6));
}

#[test]
fn a_scroll_goes_the_distance_asked_over_rows_longer_than_their_guess() {
    let above = |view: f64, rows: u64| {
        let mut list = ListWindow::new(view, Overscan::default());
        list.splice(0..0, guessed(0..rows).chain(exact((rows..rows + 50).map(|key| (key, 100.0)))));
        list.reveal(&rows, RevealAlign::Start);
        assert_eq!(paint(&mut list).rows[0].key, rows);
        list
    };
    for view in [100.0, 300.0, 900.0] {
        let mut list = above(view, 5);
        list.scroll_by(-300.0);
        list.scroll_by(-200.0);
        let built = painted(&mut list, 400.0);
        assert_eq!((built.rows[0].key, built.rows[0].top), (3, -300.0), "500 points of true content in a view of {view}");
    }
    // Past a hundred of them.
    let mut list = above(300.0, 200);
    list.scroll_by(-4_000.0);
    assert_eq!(tops(&painted(&mut list, 60.0))[0], (133, -20.0));
    // Aimed past the start: it is there once the rows are measured, and a turn back counts from there, each time.
    let mut list = above(300.0, 5);
    for _ in 0..10 {
        list.scroll_by(-1e9);
        list.scroll_by(30.0);
    }
    assert_eq!(tops(&painted(&mut list, 400.0)), [(0, -30.0)]);

    // Past the start by the guesses, and back, but not by the true content.
    let mut list = above(300.0, 100);
    list.scroll_by(-5_000.0);
    list.scroll_by(4_000.0);
    assert_eq!(tops(&painted(&mut list, 100.0))[0], (90, 0.0));

    for rows in [20, 3_000] {
        let mut list = ListWindow::new(300.0, Overscan::default());
        list.splice(0..0, guessed(0..rows));
        painted(&mut list, 90.0);
        list.scroll_by(f64::MAX);
        let built = painted(&mut list, 90.0);
        assert_eq!((built.rows.last().unwrap().key, built.rows.last().unwrap().top), (rows - 1, 210.0));
        assert!(list.at_end());
        for no_distance in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            list.scroll_by(no_distance);
        }
        assert_eq!(now(&list), built);
    }
}

/// Past more rows than are measured on the way: by how long the rows measured so far are, not by the guesses.
#[test]
fn a_far_scroll_goes_about_the_distance_asked() {
    for far in [30_000.0, -30_000.0] {
        let mut list = ListWindow::new(300.0, Overscan::default());
        list.splice(0..0, guessed(0..1_000));
        list.reveal(&500, RevealAlign::Start);
        painted(&mut list, 150.0);
        list.scroll_by(far);
        assert!(needed(&list).len() < 100);
        let before = painted(&mut list, 150.0);
        let rows = before.rows[0].key as f64 - 500.0;
        assert!((rows - far / 150.0).abs() < 10.0, "{rows} rows of 150 points for {far}");
        for key in 0..1_000 {
            list.set_extent(&key, Measurement::new(150.0, 1));
        }
        assert_eq!(tops(&now(&list)), tops(&before), "nothing moves once it is there");
    }
}

/// Rows brought into view by a scroll are measured while those that were in view move with it.
#[test]
fn rows_that_were_painted_are_given_while_others_are_measured() {
    let new = || {
        let mut list = ListWindow::new(500.0, Overscan::default());
        list.splice(0..0, (0..1_000).map(|key| RowEntry::pending(key, 100.0)));
        list.reveal(&500, RevealAlign::Start);
        painted(&mut list, 100.0);
        list
    };
    let missing = |list: &List| match list.window() {
        WindowRows::NotReady { known, gaps, moved, work, .. } => Some((known, gaps, moved, work)),
        _ => None,
    };
    for (delta, known, gap) in [(-150.0, 500..504, (498..500, -50.0)), (150.0, 501..505, (505..507, 350.0))] {
        let mut list = new();
        list.scroll_by(delta);
        let (rows, gaps, moved, work) = missing(&list).unwrap();
        assert_eq!((rows.range.clone(), moved, work.keys.len()), (known, true, 2));
        assert_eq!(gaps.iter().map(|gap| (gap.range.clone(), gap.top, gap.extent)).collect::<Vec<_>>(), [(gap.0, gap.1, 200.0)]);
        let after = painted(&mut list, 100.0);
        assert!(rows.rows.iter().all(|row| after.rows.contains(row)), "they stay where they were given");
    }
    // Those after the last row that is missing, where the end is kept.
    let mut chat = even(100, 100.0, 500.0).end_anchored();
    chat.mark_pending(&[97]);
    assert_eq!(tops(&missing(&chat).unwrap().0), [(98, 300.0), (99, 400.0)]);
    chat.mark_pending(&[99]);
    assert!(missing(&chat).unwrap().0.rows.is_empty(), "the last row's top hangs on its extent");
    // Not where the list may turn out to be shorter than the view, and its rows to lie at the other end.
    let list = || ListWindow::new(500.0, Overscan::default());
    for (mut list, missed) in [(list().end_aligned(), 1), (list().end_anchored(), 0)] {
        list.splice(0..0, exact([(0, 300.0), (1, 300.0)]));
        let before = top(&now(&list), 1 - missed);
        list.mark_pending(&[missed]);
        assert!(missing(&list).unwrap().0.rows.is_empty());
        assert_ne!(top(&painted(&mut list, 50.0), 1 - missed), before);
    }

    // Far away, or where the content may end sooner, or at another width, or where a row goes to the nearer edge: none.
    let places: [Change; 5] = [
        |list| {
            list.scroll_by(-250.0);
            assert!(list.reveal(&498, RevealAlign::Nearest));
        },
        |list| list.scroll_by(5_000.0),
        |list| list.thumb_drag_to(0.9),
        |list| list.mark_all_pending(),
        |list| {
            list.splice(0..498, []);
            list.scroll_by(-150.0);
        },
    ];
    for change in places {
        let mut list = new();
        change(&mut list);
        let (known, gaps, ..) = missing(&list).unwrap();
        assert!(known.rows.is_empty() && gaps.len() == 1 && gaps[0].extent >= 500.0, "{known:?} {gaps:?}");
    }
}

/// Rows of a partial frame stay where they were shown, whatever comes of the rows above them.
#[test]
fn rows_shown_while_others_are_measured_are_the_ones_that_stay() {
    let new = || {
        let mut list = ListWindow::new(500.0, Overscan::default());
        list.splice(0..0, exact((0..106).map(|key| (key, if key == 100 { 300.0 } else { 100.0 }))));
        list.splice(106..106, (106..300).map(|key| RowEntry::pending(key, 100.0)));
        list.reveal(&100, RevealAlign::Start);
        paint(&mut list);
        list.scroll_by(450.0);
        list
    };
    let known = |list: &List| match list.window() {
        WindowRows::NotReady { known, moved, .. } => (known, moved),
        WindowRows::Ready { rows, .. } => (rows, false),
    };
    let changes: [Change; 4] = [
        |list| grow(list, 101, 80.0),
        |list| assert_eq!(list.splice(101..101, exact([(1_000, 70.0), (1_001, 70.0)])), 2),
        |list| assert_eq!(list.splice(90..102, []), 0),
        // The rows that come in view turn out long.
        |_| {},
    ];
    for change in changes {
        let mut list = new();
        let (rows, moved) = known(&list);
        assert_eq!((tops(&rows)[0], moved), ((102, -50.0), true));
        assert!(list.painted(&rows));
        assert_eq!(known(&list), (rows.clone(), false), "it is on screen now");
        change(&mut list);
        assert_eq!(tops(&known(&list).0), tops(&rows));
        assert_eq!(tops(&painted(&mut list, 330.0))[..4], tops(&rows));
    }
    // Rows that show no more, or none, are not taken.
    let mut list = new();
    let (rows, _) = known(&list);
    list.scroll_by(10.0);
    assert!(!list.painted(&rows) && known(&list).1);
    list.reveal(&250, RevealAlign::Center);
    let none = known(&list).0;
    assert!(none.rows.is_empty() && !list.painted(&none) && known(&list).1);
    // Nor is one that is all under a header.
    let mut list = new();
    list.set_insets(0.0, 0.0);
    list.scroll_by(320.0);
    assert_eq!(tops(&known(&list).0), [(105, -70.0)]);
    list.set_insets(40.0, 0.0);
    assert!(known(&list).0.rows.is_empty());
    // Shown while another width is measured, they do not keep the list from its place when the width goes back.
    let mut list = even(20, 100.0, 500.0);
    list.splice(5..7, exact([(5, 300.0), (6, 250.0)]));
    list.scroll_by(520.0);
    let before = paint(&mut list);
    list.mark_all_pending();
    list.set_extent(&5, Measurement::new(100.0, 1));
    list.set_extent(&6, Measurement::new(300.0, 1));
    let rows = known(&list).0;
    assert!(rows.rows.len() == 2 && list.painted(&rows));
    painted(&mut list, 100.0);
    list.mark_all_pending();
    list.set_extent(&5, Measurement::new(300.0, 0));
    list.set_extent(&6, Measurement::new(250.0, 0));
    assert_eq!(tops(&painted(&mut list, 100.0)), tops(&before));
    // A list that stays at its end does so also after a partial frame, and so does one that a scroll brought there.
    let mut chat = even(100, 100.0, 500.0).end_anchored();
    chat.mark_pending(&[96]);
    let rows = known(&chat).0;
    assert!(chat.painted(&rows) && chat.follows_end());
    painted(&mut chat, 100.0);
    chat.scroll_by(-1_000.0);
    paint(&mut chat);
    chat.splice(100..100, guessed(100..200));
    chat.scroll_by(1_200.0);
    let rows = known(&chat).0;
    assert!(!rows.rows.is_empty() && chat.painted(&rows) && !chat.follows_end());
    let shown = chat.window_with(1_000, |_| Measurement::new(0.0, 1)).ready().unwrap();
    assert!(chat.painted(&shown) && chat.follows_end(), "the scroll met the end, as the rows after it have no height");
}

/// A caller that is told so leaves the last frame until all is known, also where no row is known or a known one may move.
#[test]
fn the_last_frame_is_worth_keeping_while_a_row_of_it_would_show() {
    let last_shows = |list: &List| match list.window() {
        WindowRows::NotReady { last_shows, .. } => Some(last_shows),
        WindowRows::Ready { .. } => None,
    };
    let new = || {
        let mut list = ListWindow::new(500.0, Overscan::default());
        list.splice(0..0, guessed(0..200));
        assert_eq!(last_shows(&list), Some(false), "nothing was painted");
        list.reveal(&181, RevealAlign::Start);
        painted(&mut list, 60.0);
        list
    };
    let cases: [(Change, bool); 6] = [
        (|list| list.scroll_by(300.0), true),
        (|list| list.scroll_by(-200.0), true),
        (|list| list.scroll_by(-2_000.0), false),
        (|list| assert!(list.reveal(&3, RevealAlign::Start)), false),
        // The end is in view by the guesses, so no row is known. One row of the last frame is left there.
        (|list| list.scroll_by(600.0), true),
        (
            |list| {
                assert!(list.rekey(&189, 1_000));
                list.scroll_by(600.0);
            },
            true,
        ),
    ];
    for (nth, (change, shows)) in cases.into_iter().enumerate() {
        let mut list = new();
        change(&mut list);
        assert_eq!(last_shows(&list), Some(shows), "case {nth}");
    }
    let mut list = even(3, 60.0, 500.0);
    paint(&mut list);
    list.mark_all_pending();
    assert_eq!(last_shows(&list), Some(true));
    list.reset();
    assert_eq!(last_shows(&list), Some(false), "it is other content now");
}

#[test]
fn a_card_that_is_opened_by_its_header_keeps_the_header_in_place() {
    let mut list = even(20, 100.0, 500.0);
    list.splice(4..5, exact([(40, 300.0)]));
    list.scroll_by(270.0);
    let before = top(&paint(&mut list), 3);
    for step in 1..=10 {
        list.set_extent(&3, Measurement::new(100.0 + 30.0 * step as f32, 1).keeping_top());
        assert_eq!(top(&paint(&mut list), 3), before);
    }
}

#[test]
fn no_row_is_given_before_it_is_known_where_another_is_revealed() {
    let lists = [ListWindow::new(500.0, Overscan::default()), ListWindow::new(500.0, Overscan::default()).end_anchored()];
    for (mut list, key) in lists.into_iter().zip([12, 48]) {
        list.splice(0..0, guessed(0..60));
        assert!(list.reveal(&key, RevealAlign::Nearest));
        while let WindowRows::NotReady { work, known, .. } = list.window() {
            list.set_extent(&work.keys[0], Measurement::new(93.0, 1));
            for row in known.rows {
                assert_eq!(top(&painted(&mut list.clone(), 93.0), row.key), row.top, "row {}", row.key);
            }
        }
    }
}

#[test]
fn what_is_shown_is_recorded_also_after_the_work_beside_it_was_done() {
    let mut list = ListWindow::new(400.0, Overscan::new(200.0, 200.0));
    list.splice(0..0, guessed(0..100));
    list.reveal(&50, RevealAlign::Start);
    let ready = match list.window_with(100, |_| Measurement::new(100.0, 1)) {
        WindowRows::Ready { rows, work } => Some((rows, work)),
        _ => None,
    };
    let (rows, work) = ready.unwrap();
    assert!(!work.keys.is_empty());
    for key in work.keys {
        list.set_extent(&key, Measurement::new(100.0, 1).answers(work.epoch));
    }
    assert!(now(&list) != rows && list.painted(&rows));
    list.mark_all_pending();
    assert!(matches!(list.window(), WindowRows::NotReady { moved: false, .. }));
    assert!(!list.painted(&rows), "nothing new is shown yet");
    painted(&mut list, 100.0);
    let rows = now(&list);
    grow(&mut list, 51, 10.0);
    assert!(!list.painted(&rows), "the rows are somewhere else now");
    assert!(list.painted(&now(&list)));
}

#[test]
fn other_content_starts_anew_only_when_told() {
    let new = || {
        let mut chat = even(100, 50.0, 500.0).end_anchored();
        chat.scroll_by(-1_000.0);
        chat.thumb_press();
        paint(&mut chat);
        chat
    };
    let other = || exact((500..600).map(|key| (key, 50.0)));
    // Emptied and filled in one pass, or replaced at once: the new rows show where the old ones did.
    let mut list = new();
    let before = tops(&now(&list));
    list.splice(0..100, []);
    list.splice(0..0, other());
    assert_eq!(tops(&now(&list)).iter().map(|row| (row.0 - 500, row.1)).collect::<Vec<_>>(), before);
    let mut list = new();
    list.splice(0..100, other());
    assert!(!list.follows_end() && !list.at_end());
    // The other way round, or in this one.
    list.reset();
    assert!(list.follows_end() && list.thumb().0 == 1.0 && top(&now(&list), 599) == 450.0);
    let mut list = new();
    list.reset();
    list.splice(0..100, guessed(500..600));
    assert!(matches!(list.window(), WindowRows::NotReady { moved: true, .. }));
    assert!(painted(&mut list, 50.0).rows.last().unwrap().key == 599 && list.follows_end());
    let mut feed = even(100, 50.0, 500.0).start_attached(false);
    feed.scroll_by(1_000.0);
    feed.reset();
    assert_eq!((feed.offset(), feed.follows_end()), (0.0, false));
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
                    WindowRows::Ready { rows, .. } => break rows,
                    WindowRows::NotReady { mut work, .. } => {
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
    assert_eq!(now(&list).rows.len(), 1, "a list of folded rows is not empty");
    list.mark_pending(&[7]);
    assert_eq!(needed(&list), [7]);
    list.mark_all_pending();
    assert_eq!(painted(&mut list, 60.0).rows.len(), 5);
    // Folded rows between others in view.
    let mut list = even(100, 50.0, 300.0);
    list.splice(3..3, exact((200..230).map(|key| (key, 0.0))));
    list.mark_all_pending();
    assert!((200..230).all(|key| needed(&list).contains(&key)));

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
        let needed = needed(&list);
        let work = list.take_measure_work(needed.len() + 30).keys;
        assert_eq!(work[..needed.len()], needed, "{name}: the window first");
        let (above, below): (Vec<u64>, Vec<u64>) = work[needed.len()..].iter().partition(|&&key| key < needed[0]);
        let (toward, away) = if back { (&above, &below) } else { (&below, &above) };
        assert!(toward.len().abs_diff(20) <= 1 && away.len().abs_diff(10) <= 1, "{name}: {toward:?} and {away:?}");
        assert!(above.is_sorted_by(|a, b| a > b) && below.is_sorted(), "outward from the window");

        assert!(list.take_measure_work(40).keys.iter().all(|key| !work.contains(key)), "no row is given twice");
        list.mark_pending(&work[..1]);
        assert_eq!(list.take_measure_work(1).keys, work[..1], "but for one marked again");
        assert!(list.rekey(&work[1], 7_000));
        assert_eq!(list.take_measure_work(1).keys, [7_000], "or one with another key, whose answer would find no row");
        assert!(list.rekey(&7_000, work[1]));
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
    // Text that streamed in since is newer than the answer.
    list.set_extent(&4, Measurement::new(95.0, 2));
    assert_eq!((answer(&mut list, 4, old.epoch), list.stamp(&4)), (MeasureResult::Stale, Some(2)));
    list.mark_pending(&[1]);
    assert_eq!((answer(&mut list, 1, old.epoch), list.stamp(&1)), (MeasureResult::Stale, None));
    assert_eq!(answer(&mut list, 2, old.epoch), MeasureResult::Set, "the others still count");
    // The same key, but another row.
    list.splice(3..4, [RowEntry::pending(3, GUESS)]);
    assert_eq!(answer(&mut list, 3, old.epoch), MeasureResult::Stale);
    let new = list.take_measure_work(2);
    assert_eq!((new.keys, answer(&mut list, 1, new.epoch)), (vec![1, 3], MeasureResult::Set));
    assert_eq!(answer(&mut list, 1, old.epoch), MeasureResult::Stale, "nor does an older answer replace a newer");
    list.mark_all_pending();
    assert_eq!((answer(&mut list, 5, new.epoch), answer(&mut list, 500, new.epoch)), (MeasureResult::Stale, MeasureResult::Missing));
}

#[test]
fn a_pass_measures_no_more_than_its_budget_and_says_what_to_paint_meanwhile() {
    let mut list = ListWindow::new(400.0, Overscan::default());
    list.splice(0..0, guessed(0..10_000));
    list.thumb_drag_to(0.5);
    let passes = |list: &mut List, by_person: bool| {
        let (mut measured, mut passes) = (0, 0);
        loop {
            let before = measured;
            let window = list.window_with(3, |_| {
                measured += 1;
                Measurement::new(25.0, 1)
            });
            passes += 1;
            match window {
                WindowRows::Ready { rows, .. } => {
                    list.painted(&rows);
                    break;
                }
                WindowRows::NotReady { moved, .. } => assert_eq!((measured, moved), (before + 3, by_person)),
            }
        }
        assert!(passes > 3 && measured < 40, "{measured} rows in {passes} passes");
    };
    passes(&mut list, true);
    list.mark_all_pending();
    passes(&mut list, false);
}

/// Rows out of view that are not measured are named, and hold up nothing.
#[test]
fn the_overscan_is_work_for_later() {
    let mut list = ListWindow::new(400.0, Overscan::new(200.0, 200.0));
    list.splice(0..0, (0..1_000).map(|key| RowEntry::pending(key, 100.0)));
    list.reveal(&500, RevealAlign::Start);
    let WindowRows::Ready { rows, work } = list.window_with(1_000, |_| Measurement::new(100.0, 1)) else {
        assert!(list.is_empty(), "it is ready once the view is measured");
        return;
    };
    assert_eq!((rows.range, &work.keys), (500..504, &vec![504, 505, 499, 498]));
    assert_eq!(list.clone().take_measure_work(3).keys, work.keys[..3], "in the order they are given out");
    // One of them measured is built only where nothing before it is a guess.
    list.set_extent(&505, Measurement::new(100.0, 1));
    assert_eq!(now(&list).range, 500..504);
    list.set_extent(&504, Measurement::new(100.0, 1));
    list.set_extent(&499, Measurement::new(100.0, 1));
    assert_eq!(now(&list).range, 499..506);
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
    assert_eq!(top(&painted(&mut other, 3_000.0), 50), -1_000.0);
    assert_eq!(top(&painted(&mut wide, 1_500.0), 50), -500.0, "the same part of it at another width");
    assert_eq!(other.position().unwrap(), saved);

    assert!(!other.restore(&SavedPosition::new(777, 0.0, 10.0, false)));
    assert!(other.restore(&SavedPosition::new(777, 0.0, 10.0, true)) && other.follows_end());
    assert!(other.restore(&SavedPosition::new(3, f64::NAN, -1.0, false)));
    assert_eq!(top(&painted(&mut other, 3_000.0), 3), 0.0);
}

#[test]
fn rows_start_end_and_are_revealed_between_the_insets() {
    let mut list = even(100, 50.0, 500.0);
    list.set_insets(40.0, 60.0);
    assert_eq!(top(&now(&list), 0), 40.0);
    list.reveal(&50, RevealAlign::Start);
    assert_eq!((top(&now(&list), 50), now(&list).rows[0].key), (40.0, 49), "the row under the header is built too");
    list.reveal(&80, RevealAlign::Nearest);
    assert_eq!(top(&now(&list), 80), 390.0);
    let before = tops(&now(&list));
    list.set_insets(100.0, 0.0);
    assert_eq!(tops(&now(&list)), before, "a header that grows covers rows, and moves none");
    list.scroll_by(1e9);
    assert!(list.at_end());
    assert_eq!(top(&now(&list), 99), 450.0);

    // A view that moved to the end as it grew goes back as it shrinks, also if a header went in between.
    list.scroll_by(-100.0);
    let before = paint(&mut list);
    list.set_view(900.0);
    paint(&mut list);
    list.set_insets(0.0, 0.0);
    assert_ne!(top(&paint(&mut list), 90), top(&before, 90));
    list.set_view(500.0);
    assert_eq!(top(&now(&list), 90), top(&before, 90));

    // The footer went and a header came where no row had been: what shows there now is held.
    let mut list = even(20, 50.0, 500.0);
    list.set_insets(0.0, 400.0);
    list.scroll_by(200.0);
    let before = paint(&mut list);
    list.set_insets(400.0, 0.0);
    assert_eq!(tops(&now(&list)), tops(&before));
}

#[test]
fn rows_added_at_the_top_show_until_the_person_scrolls() {
    let add = |list: &mut List, key: u64| list.splice(0..0, exact([(key, 50.0)]));
    let mut list = even(100, 50.0, 500.0);
    add(&mut list, 200);
    assert_eq!(tops(&now(&list))[0], (200, 0.0));
    list.scroll_by(10.0);
    list.scroll_by(-10.0);
    add(&mut list, 201);
    assert_eq!((tops(&now(&list))[0], list.offset()), ((200, 0.0), 50.0));
    let mut list = even(100, 50.0, 500.0).start_attached(false);
    paint(&mut list);
    add(&mut list, 200);
    assert_eq!((tops(&now(&list))[0], list.offset()), ((0, 0.0), 50.0));
}

#[test]
fn lists_of_few_rows_and_none_have_a_place() {
    let mut list = ListWindow::new(100.0, Overscan::default());
    list.scroll_by(10.0);
    list.thumb_drag_to(0.5);
    list.thumb_release();
    assert!(list.at_end() && list.position().is_none() && paint(&mut list).rows.is_empty() && list.take_measure_work(3).keys.is_empty());

    let rows = |given: &[(u64, f32)]| exact(given.iter().copied());
    list.splice(0..0, rows(&[(1, 250.0), (2, 60.0), (3, 300.0)]));
    list.splice(0..1, []);
    assert_eq!(tops(&now(&list)), [(2, 0.0), (3, 60.0)]);
    list.reveal(&3, RevealAlign::Start);
    list.splice(1..2, []);
    assert_eq!(tops(&now(&list)), [(2, 0.0)], "content shorter than the view is at its top");
    list = list.end_aligned();
    assert_eq!(tops(&now(&list)), [(2, 40.0)], "or at its bottom");
    list.splice(0..1, []);
    assert!(list.is_empty() && list.position().is_none());

    // A key is in the list once.
    list.splice(0..0, rows(&[(5, 50.0)]));
    assert_eq!(list.splice(0..0, rows(&[(9, 1.0), (9, 2.0), (5, 3.0)])), 1);
    assert_eq!((list.len(), list.index_of(&9), list.index_of(&5)), (2, Some(0), Some(1)));

    let mut list = even(100, 50.0, 500.0);
    list.thumb_drag_to(0.5);
    let before = now(&list);
    list.thumb_drag_to(f64::NAN);
    assert_eq!((now(&list), list.thumb().0), (before, 0.5));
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
        let built = now(&list);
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
    let changes: [(&str, Change); 18] = [
        ("window over folded rows", |list| assert!(now(list).range.len() > 20_000)),
        ("painted", |list| assert!(!paint(list).rows.is_empty())),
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
        ("mark the provisional", ListWindow::mark_provisional_pending),
        ("mark all", ListWindow::mark_all_pending),
    ];
    for (name, change) in changes {
        let old = list.clone();
        list.take_work();
        change(&mut list);
        let (looked_at, written) = (list.take_work(), list.written_since(&old));
        assert!(looked_at.max(written) < ROWS as usize / 20, "{name} looked at {looked_at} rows and wrote {written}");
    }
    assert!((0..ROWS).step_by(997).all(|key| list.stamp(&key).is_none()), "all are marked");

    // Most rows go, and some of them come back before the list forgot them.
    let old = list.clone();
    list.take_work();
    let end = list.index_of(&(ROWS - 100)).unwrap();
    list.splice(100..end, []);
    assert_eq!(list.splice(100..100, guessed(200..300)), 100);
    let (looked_at, written) = (list.take_work(), list.written_since(&old));
    assert!(looked_at < ROWS as usize / 20 && written < ROWS as usize / 5, "removal looked at {looked_at} rows and wrote {written}");
    assert_eq!((list.index_of(&200), list.index_of(&299), list.index_of(&(ROWS - 100))), (Some(100), Some(199), Some(200)));
    assert_eq!((list.index_of(&301), list.index_of(&(ROWS / 2)), old.index_of(&(ROWS - 100))), (None, None, Some(end)));
    // By and by all are forgotten, and nothing else is.
    for key in 0..3_000 {
        list.splice(150..151, guessed(ROWS * 4 + key..ROWS * 4 + key + 1));
    }
    assert_eq!((list.len(), list.index_of(&299), list.index_of(&301)), (300, Some(199), None));
}

/// Any mix of measuring, changes and marks: the rows to measure are those that a plain list of what was said of each row has.
#[test]
fn the_rows_to_measure_are_those_that_were_marked_and_no_others() {
    for seed in 1..=20 {
        let draws = &mut Draws(seed);
        let mut list = ListWindow::new(300.0, Overscan::default());
        list.splice(0..0, guessed(0..200));
        // Each row with whether it is measured, and whether that is provisional.
        let mut model: Vec<(u64, bool, bool)> = (0..200).map(|key| (key, false, false)).collect();
        for step in 0..400 {
            let at = draws.upto(model.len() - 1);
            match draws.upto(11) {
                0 => {
                    list.mark_provisional_pending();
                    model.iter_mut().filter(|row| row.2).for_each(|row| row.1 = false);
                }
                1 if draws.one_in(4) => {
                    list.mark_all_pending();
                    model.iter_mut().for_each(|row| row.1 = false);
                }
                2 => {
                    list.mark_pending([&model[at].0]);
                    model[at].1 = false;
                }
                3 => {
                    let (to, key) = ((at + draws.upto(5)).min(model.len() - 1), 1_000 + step);
                    list.splice(at..to, guessed(key..key + 1));
                    model.splice(at..to, [(key, false, false)]);
                }
                4 => {
                    // Given out, and measured or not: it is still one to measure.
                    list.take_measure_work(3);
                    list.forget_work();
                }
                _ => {
                    let provisional = draws.one_in(2);
                    let measured = Measurement::new(20.0, 7);
                    list.set_extent(&model[at].0, if provisional { measured.provisional() } else { measured });
                    (model[at].1, model[at].2) = (true, provisional);
                }
            }
            let measured: Vec<bool> = model.iter().map(|row| list.stamp(&row.0).is_some()).collect();
            assert_eq!(measured, model.iter().map(|row| row.1).collect::<Vec<_>>(), "seed {seed}, step {step}");
            let mut wanted = list.clone().take_measure_work(1_000).keys;
            wanted.sort_unstable();
            let mut missing: Vec<u64> = model.iter().filter(|row| !row.1).map(|row| row.0).collect();
            missing.sort_unstable();
            assert_eq!(wanted, missing, "seed {seed}, step {step}");
        }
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
