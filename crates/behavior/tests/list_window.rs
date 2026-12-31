//! `ListWindow` against a plain list that lays every row out again at each step, and its rule: nothing in view moves but
//! by the person's own action.

use craft_behavior::{BuiltRows, ListPosition, ListWindow, Overscan, RevealAlign, RowEntry};
use std::collections::HashMap;
use std::ops::Range;

/// A generator with a fixed seed (xorshift64*): every run gets the same input.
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

    /// A row height below 300 points in hundredths, some 0, some longer than the view.
    fn height(&mut self) -> f32 {
        match self.upto(11) {
            0 => 0.0,
            1 => self.upto(99_999) as f32 / 100.0,
            _ => self.upto(29_999) as f32 / 100.0,
        }
    }
}

const ALIGNS: [RevealAlign; 4] = [RevealAlign::Start, RevealAlign::Center, RevealAlign::End, RevealAlign::Nearest];

#[derive(Clone, Debug, PartialEq)]
enum Place {
    Top,
    Row(u64, f64),
    End,
}

#[derive(Clone, Debug)]
struct PlainRow {
    key: u64,
    extent: f32,
    stamp: Option<u64>,
    asked: bool,
}

/// The same rules as the model's, over a plain list: every place comes from a sum over all the rows.
#[derive(Clone, Debug)]
struct Plain {
    rows: Vec<PlainRow>,
    place: Place,
    aim: Option<(u64, RevealAlign)>,
    view: f64,
    overscan: (f64, f64),
    anchored: bool,
    aligned: bool,
    hold: Option<(f64, f64)>,
    moved: bool,
}

fn grid(value: f64) -> f64 {
    (value * 8_388_608.0).round() / 8_388_608.0
}

impl Plain {
    fn at(&self, key: u64) -> Option<usize> {
        self.rows.iter().position(|row| row.key == key)
    }

    fn extent(&self, at: usize) -> f64 {
        f64::from(self.rows[at].extent)
    }

    fn total(&self) -> f64 {
        (0..self.rows.len()).map(|at| self.extent(at)).sum()
    }

    /// The top of every row in the view.
    fn tops(&self) -> Vec<f64> {
        let mut starts = vec![0.0];
        for at in 0..self.rows.len() {
            starts.push(starts[at] + self.extent(at));
        }
        let to_end = self.view - self.total();
        let shift = match (&self.place, to_end >= 0.0) {
            (_, true) => {
                if self.aligned {
                    to_end
                } else {
                    0.0
                }
            }
            (Place::End, _) => to_end,
            (Place::Top, _) => 0.0,
            (Place::Row(key, top), _) => (top - starts[self.at(*key).expect("the held row is in the list")]).clamp(to_end, 0.0),
        };
        starts.iter().take(self.rows.len()).map(|start| start + shift).collect()
    }

    fn between(&self, from: f64, to: f64) -> Vec<usize> {
        let tops = self.tops();
        (0..tops.len()).filter(|&at| tops[at] < to && tops[at] + self.extent(at) > from).collect()
    }

    fn reach(&self) -> Vec<usize> {
        self.between(-self.overscan.0, self.view + self.overscan.1)
    }

    fn first(&self) -> usize {
        let tops = self.tops();
        (0..tops.len()).find(|&at| tops[at] + self.extent(at) > 0.0).unwrap_or(tops.len() - 1)
    }

    fn offset(&self) -> f64 {
        self.tops().first().map_or(0.0, |top| (-top).max(0.0))
    }

    fn most(&self) -> f64 {
        (self.total() - self.view).max(0.0)
    }

    fn at_end(&self) -> bool {
        self.rows.is_empty() || self.tops()[0] + self.total() - self.view <= 0.5
    }

    fn thumb(&self) -> (f64, f64) {
        match self.hold {
            Some(hold) => hold,
            None if self.most() == 0.0 => (0.0, 1.0),
            None => (if self.place == Place::End { 1.0 } else { self.offset() / self.most() }, self.view / self.total()),
        }
    }

    fn settle(&mut self) {
        if self.rows.is_empty() {
            self.aim = None;
            self.place = if self.anchored || self.place == Place::End { Place::End } else { Place::Top };
            return;
        }
        self.aim = self.aim.take().filter(|(key, _)| self.at(*key).is_some());
        if let Some((key, align)) = self.aim {
            let at = self.at(key).unwrap();
            let (top, extent) = (self.tops()[at], self.extent(at));
            let long = extent > self.view;
            let align = match align {
                RevealAlign::Nearest | RevealAlign::Center if long => RevealAlign::Start,
                RevealAlign::Nearest if top < 0.0 => RevealAlign::Start,
                RevealAlign::Nearest if top + extent > self.view => RevealAlign::End,
                align => align,
            };
            match align {
                RevealAlign::Start => self.place = Place::Row(key, 0.0),
                RevealAlign::End => self.place = Place::Row(key, self.view - extent),
                RevealAlign::Center => self.place = Place::Row(key, grid((self.view - extent) / 2.0)),
                _ => {}
            }
            // A long row may turn out short: only an edge that was chosen by where the row lay is kept.
            if !long {
                self.aim = Some((key, align));
            }
        }
        if self.reach().iter().any(|&at| self.rows[at].stamp.is_none()) {
            return;
        }
        self.aim = None;
        let tops = self.tops();
        let at_edge = matches!(self.place, Place::Row(key, top) if tops[self.at(key).unwrap()] != top);
        if self.anchored && (self.moved || at_edge) && self.at_end() {
            self.place = Place::End;
        } else if self.place != Place::End {
            let first = self.first();
            self.place = Place::Row(self.rows[first].key, tops[first]);
        }
        self.moved = false;
    }

    /// Moves the row that names the position to `top`, and names it by one that was on screen while one is.
    fn move_by(&mut self, delta: f64) {
        let held = match self.place {
            Place::Row(key, _) => self.at(key).unwrap(),
            Place::End => self.rows.len() - 1,
            Place::Top => 0,
        };
        self.place = Place::Row(self.rows[held].key, grid(self.tops()[held] - delta));
        let view = self.between(0.0, self.view);
        let measured = |at: &&usize| self.rows[**at].stamp.is_some();
        let next = if view.contains(&held) {
            held
        } else if view.first().is_none_or(|&first| held < first) {
            *view.iter().find(measured).unwrap_or(&self.first())
        } else {
            *view.iter().rev().find(measured).unwrap_or(&self.first())
        };
        self.place = Place::Row(self.rows[next].key, self.tops()[next]);
        self.aim = None;
        self.moved = true;
        self.settle();
    }

    fn scroll_by(&mut self, delta: f64) {
        let at_limit = if delta < 0.0 { self.offset() == 0.0 } else { self.place == Place::End || delta == 0.0 };
        if !at_limit && !self.rows.is_empty() {
            self.move_by(delta);
        }
    }

    fn reveal(&mut self, key: u64, align: RevealAlign) {
        if self.at(key).is_some() {
            (self.aim, self.moved) = (Some((key, align)), true);
            self.settle();
        }
    }

    fn follow_end(&mut self) {
        (self.place, self.aim) = (Place::End, None);
        self.settle();
    }

    fn drag(&mut self, share: f64) {
        let (from, size) = self.thumb();
        self.hold = Some((share, size));
        if share == from || self.most() == 0.0 {
            return;
        }
        if share == 1.0 && self.anchored {
            self.follow_end();
        } else if share == 1.0 {
            self.reveal(self.rows[self.rows.len() - 1].key, RevealAlign::End);
        } else if share == 0.0 {
            self.reveal(self.rows[0].key, RevealAlign::Start);
        } else {
            let (offset, most) = (self.offset(), self.most());
            let to = if share > from { offset + (most - offset) * ((share - from) / (1.0 - from)) } else { offset * (share / from) };
            self.move_by(to - offset);
        }
    }

    fn set_extent(&mut self, at: usize, extent: f32, stamp: u64) {
        let row = &mut self.rows[at];
        let old = std::mem::replace(&mut row.extent, extent);
        row.stamp = Some(stamp);
        if let Place::Row(key, top) = self.place {
            let (bottom, new_bottom) = (top + f64::from(old), top + f64::from(extent));
            if key == row.key && bottom > 0.0 && new_bottom <= 0.0 {
                self.place = Place::Row(key, bottom - f64::from(extent));
            }
        }
        self.settle();
    }

    fn splice(&mut self, range: Range<usize>, rows: Vec<PlainRow>) {
        let tops = self.tops();
        let held = match self.place {
            Place::Row(key, _) => self.at(key).filter(|at| range.contains(at)),
            Place::Top if !self.rows.is_empty() && range.contains(&0) => Some(0),
            _ => None,
        };
        let old: Vec<u64> = self.rows.iter().map(|row| row.key).collect();
        self.rows.splice(range.clone(), rows);
        let Some(held) = held else { return self.settle() };
        let stays = (held..=range.end).find(|&at| at < old.len() && tops[at] < self.view && self.at(old[at]).is_some());
        self.place = if let Some(at) = stays {
            Place::Row(old[at], tops[at])
        } else if let Some(row) = self.rows.get(range.start) {
            Place::Row(row.key, tops[held].max(0.0))
        } else if let Some(row) = self.rows.last() {
            Place::Row(row.key, tops[held].max(0.0) - f64::from(row.extent))
        } else {
            Place::Top
        };
        self.settle();
    }
}

fn assert_alike(model: &ListWindow<u64>, plain: &Plain, step: &str) {
    let built = model.window();
    let (reach, tops) = (plain.reach(), plain.tops());
    let shown: Vec<_> = built.rows.iter().map(|row| (row.key, row.top, row.extent, row.stamp)).collect();
    let expected: Vec<_> = reach.iter().map(|&at| (plain.rows[at].key, tops[at], plain.rows[at].extent, plain.rows[at].stamp)).collect();
    assert_eq!(shown, expected, "{step}: rows with their tops");
    let pending: Vec<u64> = shown.iter().filter(|row| row.3.is_none()).map(|row| row.0).collect();
    assert_eq!(built.pending, pending, "{step}: rows to measure");
    assert!(reach.is_empty() || built.range == (reach[0]..reach[reach.len() - 1] + 1), "{step}");
    assert_eq!((model.len(), model.total(), model.offset()), (plain.rows.len(), plain.total(), plain.offset()), "{step}");
    assert_eq!((model.at_end(), model.follows_end(), model.thumb()), (plain.at_end(), plain.place == Place::End, plain.thumb()), "{step}");
    // Never room past an end that content could fill.
    assert!(model.offset() <= (model.total() - plain.view).max(0.0), "{step}: past the end");
    match model.position() {
        None => assert!(model.is_empty()),
        Some(ListPosition::Row(anchor)) => {
            let first = plain.first();
            assert_eq!((anchor.key, anchor.offset), (plain.rows[first].key, -tops[first]), "{step}: the anchor");
        }
        Some(_) => assert!(model.follows_end()),
    }
}

fn entry(row: &PlainRow) -> RowEntry<u64> {
    row.stamp.map_or_else(|| RowEntry::pending(row.key, row.extent), |stamp| RowEntry::exact(row.key, row.extent, stamp))
}

fn new_rows(draws: &mut Draws, next: &mut u64, count: usize) -> Vec<PlainRow> {
    let mut row = || {
        *next += 1;
        let stamp = (!draws.one_in(2)).then_some(*next);
        let extent = if stamp.is_some() { draws.height() } else { draws.height().max(1.0) };
        PlainRow { key: *next, extent, stamp, asked: false }
    };
    (0..count).map(|_| row()).collect()
}

/// One random operation on both. The positions it takes are those of the plain list.
fn operate(draws: &mut Draws, model: &mut ListWindow<u64>, plain: &mut Plain, next: &mut u64) -> &'static str {
    let len = plain.rows.len();
    let any = draws.upto(len.saturating_sub(1));
    // Often a row near the view, where the rules differ.
    let near = plain.reach().first().map_or(0, |first| (first + draws.upto(8)).saturating_sub(2)).min(len.saturating_sub(1));
    let at = if draws.one_in(3) { any } else { near };
    let key = plain.rows.get(at).map_or(0, |row| row.key);
    match draws.upto(17) {
        0..=2 => {
            let far = if draws.one_in(5) { 40_000 } else { 400 };
            let delta = (draws.upto(2 * far) as f64 - far as f64) / 7.0;
            model.scroll_by(delta);
            plain.scroll_by(delta);
            "scroll"
        }
        3 => {
            let align = ALIGNS[draws.upto(3)];
            assert_eq!(model.reveal(&key, align), len > 0);
            plain.reveal(key, align);
            "reveal"
        }
        4 => {
            model.follow_end();
            plain.follow_end();
            "follow the end"
        }
        5 | 6 => {
            let share = [0.0, 1.0, draws.upto(1000) as f64 / 1000.0, draws.upto(1000) as f64 / 1000.0][draws.upto(3)];
            model.thumb_drag_to(share);
            plain.drag(share);
            "drag the thumb"
        }
        7 => {
            model.thumb_release();
            plain.hold = None;
            "release the thumb"
        }
        8 => {
            plain.view = f64::from(draws.upto(900) as u16);
            model.set_view(plain.view);
            plain.settle();
            "resize"
        }
        9 | 10 if len > 0 => {
            let (extent, stamp) = (draws.height(), draws.upto(9) as u64);
            assert!(model.set_extent(&key, extent, stamp));
            plain.set_extent(at, extent, stamp);
            "measure one row"
        }
        11 if len > 0 => {
            // The last row grows, as text that streams in.
            let (last, stamp) = (len - 1, 7);
            let extent = plain.rows[last].extent + 13.37;
            model.set_extent(&plain.rows[last].key, extent, stamp);
            plain.set_extent(last, extent, stamp);
            "grow the last row"
        }
        12 | 13 => {
            let start = [0, len, at, at][draws.upto(3)];
            let end = if draws.one_in(40) { len } else { (start + draws.upto(5)).min(len) };
            let count = draws.upto(if len > 150 { 2 } else { 12 });
            let mut rows = new_rows(draws, next, count);
            if draws.one_in(3) {
                // Some of the removed rows come back among the new ones.
                rows.extend(plain.rows[start..end].iter().filter(|row| row.key % 2 == 0).cloned());
            }
            for row in &mut rows {
                row.asked = false;
                if row.stamp.is_none() && row.extent == 0.0 {
                    row.extent = 1.0;
                }
            }
            assert_eq!(model.splice(start..end, rows.iter().map(entry)), rows.len());
            plain.splice(start..end, rows);
            "splice"
        }
        14 => {
            model.mark_pending([&key, &u64::MAX]);
            if let Some(row) = plain.rows.get_mut(at) {
                (row.stamp, row.asked) = (None, false);
            }
            "mark one"
        }
        15 if draws.one_in(3) => {
            model.mark_all_pending();
            plain.rows.iter_mut().for_each(|row| (row.stamp, row.asked) = (None, false));
            "mark all"
        }
        16 => {
            let window = plain.reach();
            let work = model.take_measure_work(4);
            let in_window: Vec<u64> = window.iter().filter(|&&at| wanted(&plain.rows[at])).map(|&at| plain.rows[at].key).take(4).collect();
            assert_eq!(work[..in_window.len()], in_window, "the window's rows first");
            assert_eq!(work.len(), plain.rows.iter().filter(|row| wanted(row)).count().min(4));
            for key in &work {
                let row = plain.rows.iter_mut().find(|row| row.key == *key).unwrap();
                assert!(wanted(row), "given twice");
                row.asked = true;
            }
            "take work"
        }
        _ => {
            // Some of the rows to measure, in any order.
            let mut pending = model.window().pending;
            while !pending.is_empty() && !draws.one_in(6) {
                let key = pending.swap_remove(draws.upto(pending.len() - 1));
                let extent = draws.height();
                model.set_extent(&key, extent, 1);
                plain.set_extent(plain.at(key).unwrap(), extent, 1);
            }
            "measure the window"
        }
    }
}

fn wanted(row: &PlainRow) -> bool {
    row.stamp.is_none() && !row.asked
}

#[test]
fn a_list_shows_what_a_plain_layout_of_all_its_rows_does_after_any_operations() {
    for (seed, anchored, aligned) in [(1, false, false), (2, true, false), (3, false, true), (4, true, true), (5, false, false), (6, true, false)] {
        let mut draws = Draws(0x5eed_9a7f * seed);
        let overscan = (draws.upto(300) as f64, draws.upto(300) as f64);
        let mut model = ListWindow::new(300.0, Overscan::new(overscan.0, overscan.1));
        if anchored {
            model = model.end_anchored();
        }
        if aligned {
            model = model.end_aligned();
        }
        let place = if anchored { Place::End } else { Place::Top };
        let mut plain = Plain { rows: Vec::new(), place, aim: None, view: 300.0, overscan, anchored, aligned, hold: None, moved: false };
        let (mut next, mut longest) = (0, 0);
        for step in 0..2_000 {
            let done = operate(&mut draws, &mut model, &mut plain, &mut next);
            assert_alike(&model, &plain, &format!("seed {seed}, step {step}, {done}"));
            longest = longest.max(model.len());
        }
        assert!(longest > 100, "the list got at most {longest} rows");
    }
}

/// What a caller's measuring gives: a height by the row's key and the width, far from any guess.
fn true_height(key: u64, width: u64) -> f32 {
    ((key * 7_919 + width * 104_729) % 30_011) as f32 / 100.0 + 1.0
}

/// Measures until the view can be painted, the rows in any order, and gives what is painted.
fn paint(draws: &mut Draws, list: &mut ListWindow<u64>, width: u64) -> BuiltRows<u64> {
    loop {
        let mut built = list.window();
        if built.pending.is_empty() {
            return built;
        }
        while !built.pending.is_empty() {
            let key = built.pending.swap_remove(draws.upto(built.pending.len() - 1));
            list.set_extent(&key, true_height(key, width), width);
        }
    }
}

/// The rows of `built` that show in a view of `view` points.
fn in_view(built: &BuiltRows<u64>, view: f64) -> Vec<(u64, f64, f32)> {
    built.rows.iter().filter(|row| row.top < view && row.top + f64::from(row.extent) > 0.0).map(|row| (row.key, row.top, row.extent)).collect()
}

fn guessed(keys: Range<u64>) -> impl Iterator<Item = RowEntry<u64>> {
    keys.map(|key| RowEntry::pending(key, 40.0))
}

/// Every row painted before and after a change keeps its top, bit for bit, down to the first one that changed, which keeps
/// its top too, or its bottom where it would have left the view.
fn assert_unmoved(before: &[(u64, f64, f32)], after: &[(u64, f64, f32)], change: &str) -> usize {
    let new: HashMap<u64, (f64, f32)> = after.iter().map(|&(key, top, extent)| (key, (top, extent))).collect();
    let mut kept = 0;
    for &(key, top, extent) in before {
        let Some(&(new_top, new_extent)) = new.get(&key) else { continue };
        let leaves = top + f64::from(new_extent) <= 0.0;
        let held = if leaves { top + f64::from(extent) - f64::from(new_extent) } else { top };
        assert_eq!(new_top, held, "row {key} moved: {change}");
        kept += 1;
        if new_extent != extent {
            break;
        }
    }
    kept
}

#[test]
fn no_row_on_screen_moves_when_the_list_changes_around_it() {
    const VIEW: f64 = 700.0;
    let mut draws = Draws(0x5eed_9a7f);
    let (mut next, mut width, mut compared) = (4_000, 1, 0);
    let mut list = ListWindow::new(VIEW, Overscan::new(200.0, 200.0));
    list.splice(0..0, guessed(0..next));
    for step in 0..1_000 {
        // Anywhere but near the ends, where the content can move the view.
        let middle = *list.key_at(list.len() / 4 + draws.upto(list.len() / 2)).unwrap();
        list.reveal(&middle, ALIGNS[draws.upto(3)]);
        let painted = paint(&mut draws, &mut list, width);
        let before = in_view(&painted, VIEW);
        let (first, len) = (painted.range.start, list.len());
        let change = match draws.upto(5) {
            0 => {
                // Work measured out of view, above it and below it.
                for key in list.take_measure_work(40) {
                    list.set_extent(&key, true_height(key, width), width);
                }
                "rows out of view are measured"
            }
            1 => {
                width += 1;
                list.mark_all_pending();
                "the width changes"
            }
            2 => {
                let at = first + draws.upto(painted.rows.len());
                next += 5;
                list.splice(at..at, guessed(next - 5..next));
                // In view the new rows push those below them: only the rows above them are to stay.
                if (first..painted.range.end).contains(&at) { "" } else { "rows are inserted" }
            }
            3 => {
                let at = draws.upto(first - 1);
                list.splice(at..at + draws.upto(9), guessed(next..next + 9));
                next += 9;
                "rows above are replaced"
            }
            4 => {
                let at = draws.upto(first);
                list.splice(at..at + draws.upto(first - at), []);
                next += 1;
                list.splice(list.len()..list.len(), guessed(next - 1..next));
                "rows above are folded away and one is added at the end"
            }
            _ => {
                let (key, _, extent) = before[draws.upto(before.len() - 1)];
                list.set_extent(&key, extent + 55.5, width);
                "a row in view grows"
            }
        };
        let after = paint(&mut draws, &mut list, width);
        if change.is_empty() {
            assert_eq!(in_view(&after, VIEW)[0].1, before[0].1, "step {step}: the first row moved");
        } else {
            compared += assert_unmoved(&before, &in_view(&after, VIEW), &format!("{change}, step {step}"));
        }
        while list.len() < 2_000.max(len) {
            next += 500;
            list.splice(0..0, guessed(next - 500..next));
        }
    }
    assert!(compared > 2_000, "{compared} rows compared");
}

#[test]
fn rows_on_screen_move_by_the_scroll_and_not_by_the_rows_it_brings_into_view() {
    const VIEW: f64 = 700.0;
    let mut draws = Draws(0x5eed_9a7f);
    let mut list = ListWindow::new(VIEW, Overscan::default());
    list.splice(0..0, guessed(0..20_000));
    let mut compared = 0;
    for step in 0..1_500 {
        if step % 50 == 0 {
            list.mark_all_pending();
            list.reveal(&(5_000 + draws.upto(10_000) as u64), RevealAlign::Start);
        }
        let before = in_view(&paint(&mut draws, &mut list, step / 50), VIEW);
        // Several notches before the next paint.
        let deltas: Vec<f64> = (0..=draws.upto(2)).map(|_| draws.upto(1_200) as f64 / 4.0 - 150.0).collect();
        deltas.iter().for_each(|&delta| list.scroll_by(delta));
        let moved: f64 = deltas.iter().sum();
        let after: HashMap<u64, f64> = in_view(&paint(&mut draws, &mut list, step / 50), VIEW).into_iter().map(|row| (row.0, row.1)).collect();
        for (key, top, _) in before {
            if let Some(&now) = after.get(&key) {
                assert_eq!(now, top - moved, "row {key}, step {step}, scrolled by {deltas:?}");
                compared += 1;
            }
        }
    }
    assert!(compared > 3_000, "{compared} rows compared");
}

#[test]
fn the_end_keeps_its_place_while_the_last_row_grows_until_the_person_scrolls_away() {
    let mut list = ListWindow::new(500.0, Overscan::default()).end_anchored();
    list.splice(0..0, (0..100).map(|key| RowEntry::exact(key, 30.0, 0)));
    let bottom = |list: &ListWindow<u64>| list.window().rows.last().map(|row| (row.key, row.top + f64::from(row.extent)));
    assert_eq!(bottom(&list), Some((99, 500.0)));
    list.set_extent(&99, 80.0, 1);
    list.splice(100..100, [RowEntry::exact(100, 25.0, 0)]);
    assert_eq!(bottom(&list), Some((100, 500.0)));

    list.scroll_by(-20.0);
    let before = list.window();
    list.set_extent(&100, 400.0, 1);
    assert!(!list.follows_end() && !list.at_end());
    assert_eq!(list.window().rows[0].top, before.rows[0].top, "text that streams in moves nothing for a person who scrolled away");

    list.scroll_by(1_000.0);
    assert!(list.follows_end(), "back at the end it follows again");
    list.stop_following();
    list.set_extent(&100, 450.0, 2);
    assert!(!list.follows_end() && list.offset() > 0.0 && !list.at_end(), "the row the person opened grows below");
}

/// The thumb stands where the pointer put it, and holding it still holds the content still, while rows above are measured.
#[test]
fn a_held_thumb_neither_slips_nor_moves_the_content_while_rows_are_measured() {
    let mut draws = Draws(0x5eed_9a7f);
    let mut list = ListWindow::new(600.0, Overscan::new(100.0, 100.0));
    list.splice(0..0, guessed(0..10_000));
    list.thumb_press();
    let size = list.thumb().1;
    let mut offset = list.offset();
    for step in 1..=100 {
        let share = f64::from(step) / 100.0;
        list.thumb_drag_to(share);
        assert!(list.offset() > offset, "the content goes the way of the thumb at {share}");
        let before = in_view(&paint(&mut draws, &mut list, 1), 600.0);
        for key in list.take_measure_work(30) {
            list.set_extent(&key, true_height(key, 1), 1);
        }
        list.thumb_drag_to(share);
        assert_eq!(list.thumb(), (share, size), "the thumb slipped");
        if step < 100 {
            assert_unmoved(&before, &in_view(&paint(&mut draws, &mut list, 1), 600.0), "the thumb is held still");
        }
        offset = list.offset();
    }
    paint(&mut draws, &mut list, 1);
    assert!(list.at_end(), "the thumb's end is the content's end");
    list.thumb_release();
    assert!(list.thumb().1 < size, "the content is longer than its guess");
    list.thumb_drag_to(0.0);
    paint(&mut draws, &mut list, 1);
    assert_eq!(list.offset(), 0.0);
}

/// A revealed row lands where it was asked to, although it and its neighbours were guesses until then.
#[test]
fn a_revealed_row_lands_in_its_place_once_it_is_measured() {
    let mut draws = Draws(0x5eed_9a7f);
    for (nth, align) in ALIGNS.into_iter().cycle().take(40).enumerate() {
        let mut list = ListWindow::new(600.0, Overscan::new(50.0, 50.0));
        list.splice(0..0, guessed(0..1_000));
        let (key, width) = (300 + draws.upto(400) as u64, nth as u64);
        assert!(list.reveal(&key, align) && !list.reveal(&5_000, align));
        let built = paint(&mut draws, &mut list, width);
        let row = built.rows.iter().find(|row| row.key == key).unwrap();
        let bottom = row.top + f64::from(row.extent);
        match align {
            RevealAlign::Start => assert_eq!(row.top, 0.0),
            RevealAlign::Center => assert!((row.top - (600.0 - bottom)).abs() < 0.001, "{row:?}"),
            _ => assert_eq!(bottom, 600.0),
        }
    }
}

/// Room that ends short of the view is filled, and a list that was at neither end can only then move.
#[test]
fn lists_of_few_rows_and_none_have_a_place() {
    let mut list = ListWindow::new(100.0, Overscan::default());
    let shown = |list: &ListWindow<u64>| list.window().rows.iter().map(|row| (row.key, row.top)).collect::<Vec<_>>();
    list.scroll_by(10.0);
    list.thumb_drag_to(0.5);
    list.thumb_release();
    assert!(list.at_end() && list.position().is_none() && shown(&list).is_empty() && list.take_measure_work(3).is_empty());

    // One row longer than the view: it scrolls to its end and holds its top as it grows.
    list.splice(0..0, [RowEntry::exact(1, 250.0, 0)]);
    list.scroll_by(500.0);
    assert_eq!((shown(&list), list.at_end()), (vec![(1, -150.0)], true));
    list.set_extent(&1, 900.0, 1);
    assert_eq!((shown(&list), list.at_end()), (vec![(1, -150.0)], false));

    // The row in view goes: the next takes the view's top edge, or the one before it the bottom.
    list.splice(1..1, [RowEntry::exact(2, 60.0, 0), RowEntry::exact(3, 300.0, 0)]);
    list.splice(0..1, []);
    assert_eq!(shown(&list), [(2, 0.0), (3, 60.0)]);
    list.reveal(&3, RevealAlign::Start);
    list.splice(1..2, []);
    assert_eq!(shown(&list), [(2, 0.0)], "content shorter than the view is at its top");
    list.splice(0..1, []);
    assert!(list.is_empty() && list.position().is_none());

    // Rows of no extent take no room and hold no position, but between others they are in view.
    list.splice(0..0, [(4, 0.0), (5, 50.0), (6, 0.0), (7, 90.0), (8, 0.0)].map(|(key, extent)| RowEntry::exact(key, extent, 0)));
    assert_eq!(shown(&list), [(5, 0.0), (6, 50.0), (7, 50.0)]);

    // A key is in the list once.
    assert_eq!(list.splice(0..0, [RowEntry::exact(9, 1.0, 0), RowEntry::exact(9, 2.0, 0), RowEntry::exact(5, 3.0, 0)]), 1);
    assert_eq!((list.len(), list.index_of(&9), list.index_of(&5)), (6, Some(0), Some(2)));
}

#[test]
fn work_to_measure_starts_at_the_window_and_leans_the_way_of_the_scroll() {
    for direction in [1.0, -1.0] {
        let mut list = ListWindow::new(400.0, Overscan::default());
        list.splice(0..0, guessed(0..1_000));
        list.reveal(&500, RevealAlign::Start);
        list.scroll_by(direction * 40.0);
        let window = list.window().range;
        let work = list.take_measure_work(40);
        assert_eq!(work[..window.len()], list.window().pending, "the window first");
        let (above, below): (Vec<u64>, Vec<u64>) = work[window.len()..].iter().partition(|&&key| (key as usize) < window.start);
        let (toward, away) = if direction > 0.0 { (&below, &above) } else { (&above, &below) };
        assert!(toward.len() > away.len() && !away.is_empty(), "{toward:?} and {away:?}");
        assert!(above.is_sorted_by(|a, b| a > b) && below.is_sorted(), "outward from the window");
        assert!(list.take_measure_work(40).iter().all(|key| !work.contains(key)), "no row is given twice");
        list.mark_pending([&work[0]]);
        assert_eq!(list.take_measure_work(1), work[..1], "but for one marked again");
    }
}

/// Each operation looks at a small part of a long list, and a change to its extents writes a small part.
#[test]
fn an_operation_looks_at_a_small_part_of_a_long_list() {
    const ROWS: u64 = 100_000;
    type Change = fn(&mut ListWindow<u64>);
    let mut list = ListWindow::new(900.0, Overscan::new(900.0, 900.0));
    list.splice(0..0, guessed(0..ROWS));
    list.reveal(&(ROWS / 2), RevealAlign::Center);
    let changes: [(&str, Change); 14] = [
        ("window", |list| assert!(!list.window().rows.is_empty())),
        ("a short scroll", |list| list.scroll_by(-250.0)),
        ("a far scroll", |list| list.scroll_by(1_000_000.0)),
        ("reveal", |list| assert!(list.reveal(&77, RevealAlign::Nearest))),
        ("follow the end", ListWindow::follow_end),
        ("drag", |list| list.thumb_drag_to(0.25)),
        ("release", ListWindow::thumb_release),
        ("resize", |list| list.set_view(1_000.0)),
        ("measure above", |list| assert!(list.set_extent(&3, 71.0, 1))),
        ("measure in view", |list| assert!(list.set_extent(&list.window().pending[0].clone(), 71.0, 1))),
        ("insert", |list| assert_eq!(list.splice(10..10, [RowEntry::pending(ROWS, 9.0)]), 1)),
        ("remove the rows in view", |list| assert_eq!(list.splice(list.window().range, []), 0)),
        ("mark", |list| list.mark_pending([&3])),
        ("take work", |list| assert_eq!(list.take_measure_work(20).len(), 20)),
    ];
    list.take_work();
    for (name, change) in changes {
        let extents = list.extents().clone();
        change(&mut list);
        let (looked_at, written) = (list.take_work(), list.extents().written_since(&extents));
        assert!(looked_at.max(written) < ROWS as usize / 25, "{name} looked at {looked_at} rows and wrote {written}");
    }
}

#[test]
fn two_million_rows_scroll_to_any_place() {
    const ROWS: u64 = 2_000_000;
    let mut draws = Draws(0x5eed_9a7f);
    let mut list = ListWindow::new(900.0, Overscan::new(300.0, 300.0));
    list.splice(0..0, guessed(0..ROWS));
    for share in [0.9, 0.1, 0.5] {
        list.thumb_drag_to(share);
        list.thumb_release();
        let before = in_view(&paint(&mut draws, &mut list, 1), 900.0);
        assert!((list.thumb().0 - share).abs() < 0.01);
        list.splice(0..1_000, guessed(ROWS + (share * 10.0) as u64 * 1_000..ROWS + (share * 10.0) as u64 * 1_000 + 500));
        assert_eq!(assert_unmoved(&before, &in_view(&paint(&mut draws, &mut list, 1), 900.0), "rows far above go"), before.len());
    }
}
