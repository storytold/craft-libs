//! How a [`RowWindow`] comes to have the rows of its source, which tells of no change: in a few looks however long the list is.

use super::{RowWindow, given, measurement};
use crate::extent_cache::ExtentKey;
use crate::item_source::{ItemSource, RowExtent};
use crate::list_window::{ListWindow, Measurement, RevealAlign, RowEntry};
use std::hash::Hash;
use std::ops::Range;

/// Up to this many rows are read at once where they come; of more, each is read when it is needed.
const READ_AT_ONCE: usize = 256;
/// A list up to this long is brought in line with one pass over its rows.
const SHORT: usize = 1024;
/// The rows looked at for how high the rows that are not read are.
const GUESSES: usize = 16;
/// The rows looked for in the source to find the stretches that stayed together.
const MOST_LOOKS: usize = 1024;
/// The stretches that are kept, each of which takes a change of the list of its own.
const MOST_STRETCHES: usize = 64;
/// The rows to each side that are looked for where none that was in view is left.
const MOST_BESIDE: usize = 256;

/// The position of a row in the list and where the source has it now.
#[derive(Clone, Copy, Debug)]
struct Look {
    nth: usize,
    at: usize,
    now: Option<usize>,
}

/// Rows of the list that lie as they do in the source, where the first of them is at `now`.
#[derive(Clone, Debug)]
struct Stretch {
    rows: Range<usize>,
    now: usize,
}

impl Stretch {
    fn end(&self) -> usize {
        self.now + self.rows.len()
    }
}

/// Adds a row of the list to `stretches`. False if it comes before one of them.
fn add(stretches: &mut Vec<Stretch>, at: usize, now: usize) -> bool {
    match stretches.last_mut() {
        Some(last) if at < last.rows.end => true,
        Some(last) if now < last.end() => false,
        Some(last) if at == last.rows.end && now == last.end() => {
            last.rows.end += 1;
            true
        }
        _ => {
            stretches.push(Stretch { rows: at..at + 1, now });
            true
        }
    }
}

impl<K: Clone + Eq + Hash> RowWindow<K> {
    /// The position of `key`, from the list or, where it did not read the row yet, from the source.
    pub fn find(&mut self, source: &(impl ItemSource<K> + ?Sized), key: &K) -> Option<usize> {
        if let Some(at) = self.list.index_of(key) {
            return Some(at);
        }
        if !self.list.has_unread() {
            return None;
        }
        let at = source.index_of(key)?;
        if let Some(by) = self.key
            && self.list.len() == source.len()
        {
            self.read(source, at, &by);
        }
        Some(at)
    }

    /// As [`ListWindow::reveal`] for entry `at` of the source, whose key the list may not have read yet. Before the first
    /// [`arrange`](Self::arrange), and where the source changed since the last, the list goes there as it is arranged.
    pub fn reveal_row(&mut self, source: &(impl ItemSource<K> + ?Sized), at: usize, align: RevealAlign) {
        if at >= source.len() {
            return;
        }
        let Some(key) = self.key.filter(|_| self.list.len() == source.len()) else {
            self.list.reveal_later(source.key(at), align);
            return;
        };
        self.read(source, at, &key);
        self.list.reveal(&source.key(at), align);
    }

    /// The height of entry `at`, if nothing has to be measured for it, and what it is for.
    pub(super) fn known(&self, source: &(impl ItemSource<K> + ?Sized), at: usize, key: &ExtentKey) -> Result<Measurement, f32> {
        let guess = match source.extent(at, key) {
            RowExtent::Exact(extent) => return Ok(given(extent, source.content(at))),
            RowExtent::Pending { guess } => guess,
        };
        let content = source.content(at).ok_or(guess)?;
        self.memory.find(content, key).map(|extent| measurement(extent, Some(content))).ok_or(guess)
    }

    /// Reads the key of the row at `at`. False if the source has the key twice.
    fn read(&mut self, source: &(impl ItemSource<K> + ?Sized), at: usize, key: &ExtentKey) -> bool {
        if !self.list.is_unread(at) {
            return true;
        }
        let row = source.key(at);
        if let Some(there) = self.list.index_of(&row) {
            if there < source.len() && source.key(there) == row {
                return false;
            }
            // The row was there, and is here now.
            self.list.forget(there);
        }
        let before = self.before.as_ref().and_then(|before| before.entry(&row));
        self.list.read_as(at, before.unwrap_or_else(|| RowEntry::pending(row, source.extent(at, key).about())))
    }

    /// Reads the keys of the rows at `rows`.
    pub(super) fn read_all(&mut self, source: &(impl ItemSource<K> + ?Sized), rows: &[usize], key: &ExtentKey) {
        for &at in rows.iter().filter(|at| **at < source.len()) {
            if !self.read(source, at, key) {
                self.align_all(source, key);
                return;
            }
        }
        if !self.list.has_unread() {
            self.before = None;
        }
    }

    /// About how high the entries at `rows` are, by a few of them.
    fn guess(source: &(impl ItemSource<K> + ?Sized), rows: &Range<usize>, key: &ExtentKey) -> f32 {
        let looked_at: Vec<f32> =
            rows.clone().step_by(rows.len().div_ceil(GUESSES).max(1)).map(|at| source.extent(at, key).about().max(0.0)).collect();
        if looked_at.is_empty() { 0.0 } else { looked_at.iter().sum::<f32>() / looked_at.len() as f32 }
    }

    /// Puts the entries at `new` in place of the rows at `old`. A row the list has keeps what is known of it.
    fn put(&mut self, source: &(impl ItemSource<K> + ?Sized), old: Range<usize>, new: Range<usize>, key: &ExtentKey) {
        if new.len() > READ_AT_ONCE {
            self.list.splice_unread(old, new.len(), Self::guess(source, &new, key));
            return;
        }
        let entry = |at: usize| {
            let row = source.key(at);
            let listed = self.list.entry(&row).or_else(|| self.before.as_ref()?.entry(&row));
            listed.unwrap_or_else(|| match self.known(source, at, key) {
                Ok(measured) => RowEntry::measured(row, &measured),
                Err(guess) => RowEntry::pending(row, guess),
            })
        };
        let entries: Vec<RowEntry<K>> = new.map(entry).collect();
        self.list.splice(old, entries);
    }

    /// Brings the list to the length of the source by the one stretch of rows that changed: with one change in one place the
    /// known keys before it are at the places they had, and those after it all moved alike.
    fn resize(&mut self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey) {
        let (old, new, read) = (self.list.len(), source.len(), self.list.read_rows());
        let is_at = |nth: usize, to: Option<usize>| {
            let at = self.list.nth_read(nth);
            let to = to.filter(|to| *to < new);
            at.zip(to).is_some_and(|(at, to)| self.list.key_at(at).is_some_and(|listed| *listed == source.key(to)))
        };
        let stayed = |nth: usize| is_at(nth, self.list.nth_read(nth));
        let moved = |nth: usize| is_at(nth, self.list.nth_read(nth).and_then(|at| (at + new).checked_sub(old)));
        // The usual cases first: nothing known is after the change, or before it.
        let first = if read == 0 || stayed(read - 1) { read } else { first_where(0..read - 1, |nth| !stayed(nth)) };
        let last = if first == read || !moved(read - 1) { read } else { first_where(first..read - 1, moved) };
        let start = first.checked_sub(1).and_then(|nth| self.list.nth_read(nth)).map_or(0, |at| at + 1);
        let end = if last == read { old } else { self.list.nth_read(last).unwrap_or(old) };
        let Some(until) = (end + new).checked_sub(old).filter(|until| *until >= start) else {
            self.align(source, key, &[]);
            return;
        };
        if first == last && end > start {
            // None of the rows there was ever read, so any of them may be the ones that came or went.
            let changed = new.abs_diff(old);
            let (gone, came) = if new < old { (end - changed..end, until..until) } else { (end..end, end..until) };
            self.put(source, gone, came, key);
        } else if first < last && (last - first > READ_AT_ONCE || self.would_lose(source, start..end, start..until)) {
            // Few known rows change at once, so there is more than one change.
            self.align(source, key, &[]);
        } else {
            self.put(source, start..end, start..until, key);
        }
    }

    /// Whether a row that was painted last and is still in the source would be gone with the entries at `new` in place of the
    /// rows at `old`: where more than one stretch of rows changed, or where `new` is too long to be read at once.
    fn would_lose(&self, source: &(impl ItemSource<K> + ?Sized), old: Range<usize>, new: Range<usize>) -> bool {
        self.painted_keys()
            .filter(|key| self.list.index_of(key).is_some_and(|at| old.contains(&at)))
            .any(|key| source.index_of(key).is_some_and(|at| new.len() > READ_AT_ONCE || !new.contains(&at)))
    }

    /// Makes the list one of the entries of the source after any change. In a long list the stretches of rows that stayed
    /// together are found by looking for a few of the rows in the source, those in view and `others` among them. Where the
    /// changes are too many for that, as when the list is filtered or sorted, only the rows around the view get their places
    /// now, and each of the rest is read when it is needed; what was known of it counts then.
    pub(super) fn align(&mut self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey, others: &[usize]) {
        if self.list.len().max(source.len()) <= SHORT {
            self.align_all(source, key);
            return;
        }
        let stretches = self.stretches(source, others).unwrap_or_else(|| self.stretches_in_view(source));
        self.keep_stretches(source, key, &stretches);
        self.uneven = None;
    }

    fn painted_keys(&self) -> impl Iterator<Item = &K> {
        self.frame.iter().flat_map(|frame| &frame.rows).map(|(key, ..)| key)
    }

    fn look(&self, source: &(impl ItemSource<K> + ?Sized), nth: usize) -> Option<Look> {
        let at = self.list.nth_read(nth)?;
        Some(Look { nth, at, now: source.index_of(self.list.key_at(at)?).filter(|now| *now < source.len()) })
    }

    /// The stretches of rows that stayed together. Two rows that are as far from each other as they were are taken to have the
    /// same rows between them; where they have not, that is noticed when the view comes there. `None` where rows changed their
    /// order, or there are too many stretches.
    fn stretches(&self, source: &(impl ItemSource<K> + ?Sized), others: &[usize]) -> Option<Vec<Stretch>> {
        let near = self.painted_keys().chain(self.list.named()).filter_map(|key| self.list.index_of(key)).chain(others.iter().copied());
        let mut points: Vec<usize> = near.map(|at| self.list.read_before(at)).collect();
        points.extend([0, self.list.read_rows().saturating_sub(1)]);
        points.sort_unstable();
        points.dedup();
        let points: Vec<Look> = points.into_iter().filter_map(|nth| self.look(source, nth)).collect();
        let mut stretches = Vec::new();
        if let Some(first) = points.first()
            && let Some(now) = first.now
        {
            add(&mut stretches, first.at, now);
        }
        let mut waiting: Vec<(Look, Look)> = points.windows(2).rev().filter_map(|pair| Some((*pair.first()?, *pair.last()?))).collect();
        let mut looks = 0;
        while let Some((one, other)) = waiting.pop() {
            if let (Some(from), Some(to)) = (one.now, other.now)
                && to.checked_sub(from) == Some(other.at - one.at)
            {
                stretches.last_mut().filter(|last: &&mut Stretch| last.rows.end == one.at + 1)?.rows.end = other.at + 1;
                continue;
            }
            if other.nth <= one.nth + 1 {
                if other.now.is_some_and(|now| !add(&mut stretches, other.at, now)) {
                    return None;
                }
                continue;
            }
            looks += 1;
            let goes_on = looks <= MOST_LOOKS && stretches.len() <= MOST_STRETCHES;
            let middle = self.look(source, one.nth + (other.nth - one.nth) / 2).filter(|_| goes_on)?;
            // Of three that are gone all between are taken to be.
            if one.now.is_some() || other.now.is_some() || middle.now.is_some() {
                waiting.extend([(middle, other), (one, middle)]);
            }
        }
        Some(stretches)
    }

    /// The rows around the view that are still there, as far as they are in the order they had. The row that names the
    /// position comes first, and where none that was in view is left, those before and after the view do.
    fn stretches_in_view(&self, source: &(impl ItemSource<K> + ?Sized)) -> Vec<Stretch> {
        let here = |key: &K| Some((self.list.index_of(key)?, source.index_of(key).filter(|now| *now < source.len())?));
        let mut kept: Vec<(usize, usize)> = Vec::new();
        let mut keep = |(at, now): (usize, usize)| {
            let place = kept.partition_point(|row| row.0 < at);
            let is_after = place.checked_sub(1).and_then(|before| kept.get(before)).is_none_or(|before| before.0 < at && before.1 < now);
            if is_after && kept.get(place).is_none_or(|next| next.0 > at && next.1 > now) {
                kept.insert(place, (at, now));
            }
        };
        self.list.named().chain(self.painted_keys()).filter_map(here).for_each(&mut keep);
        let first = self.painted_keys().find_map(|key| self.list.index_of(key));
        if let Some(first) = first.map(|at| self.list.read_before(at)).filter(|_| kept.is_empty()) {
            let near = |nth: usize| self.look(source, nth).and_then(|look| Some((look.at, look.now?)));
            kept.extend((first.saturating_sub(MOST_BESIDE)..first).rev().find_map(near));
            let after = (first..self.list.read_rows()).take(MOST_BESIDE).find_map(near);
            kept.extend(after.filter(|after| kept.last().is_none_or(|before| before.1 < after.1)));
        }
        let mut stretches = Vec::new();
        for (at, now) in kept {
            add(&mut stretches, at, now);
        }
        stretches
    }

    /// Gives the list the rows of the source, of which it has `stretches` already.
    fn keep_stretches(&mut self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey, stretches: &[Stretch]) {
        let ends = Stretch { rows: self.list.len()..self.list.len(), now: source.len() };
        let (mut at, mut now) = (0, 0);
        let mut changed: Vec<(Range<usize>, Range<usize>)> = Vec::new();
        for stretch in stretches.iter().chain([&ends]) {
            let (old, new) = (at..stretch.rows.start, now..stretch.now);
            // Where no key was ever read there is nothing to replace.
            let is_known = self.list.read_before(old.end) > self.list.read_before(old.start);
            if is_known || old.len() != new.len() {
                changed.push((old, new));
            }
            (at, now) = (stretch.rows.end, stretch.end());
        }
        if self.before.as_ref().is_none_or(|before| before.read_rows() < self.list.read_rows()) {
            self.before = Some(self.list.clone());
        }
        let typical = self.list.typical_extent() as f32;
        let guess = if typical > 0.0 { typical } else { Self::guess(source, &(0..source.len()), key) };
        let unread: Vec<(Range<usize>, usize)> = changed.iter().map(|(old, new)| (old.clone(), new.len())).collect();
        let read = |list: &mut ListWindow<K>, before: Option<&ListWindow<K>>, at: usize| {
            let row = source.key(at);
            let entry = before.and_then(|before| before.entry(&row));
            list.read_as(at, entry.unwrap_or_else(|| RowEntry::pending(row, source.extent(at, key).about())));
        };
        let before = self.before.take();
        let mut left = READ_AT_ONCE;
        self.list.replace_unread(&unread, guess, |list| {
            for (_, new) in &changed {
                // The rest is read when it is needed, so that many small changes take no longer than one.
                if new.len() <= left {
                    left -= new.len();
                    new.clone().for_each(|at| read(list, before.as_ref(), at));
                }
            }
        });
        self.before = before.filter(|_| self.list.has_unread());
    }

    /// Makes the list one of the entries of the source, through a pass over both.
    fn align_all(&mut self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey) {
        let (old, new) = (self.list.len(), source.len());
        let same = |from: usize, to: usize| self.list.key_at(from).is_some_and(|listed| *listed == source.key(to));
        let first = (0..old.min(new)).take_while(|&at| same(at, at)).count();
        let last = (1..=old.min(new) - first).take_while(|back| same(old - back, new - back)).count();
        let guess = Self::guess(source, &(first..new - last), key);
        let entry = |at: usize| {
            let row = source.key(at);
            let listed = self.list.entry(&row).or_else(|| self.before.as_ref()?.entry(&row));
            listed.unwrap_or_else(|| RowEntry::pending(row, guess))
        };
        let entries: Vec<RowEntry<K>> = (first..new - last).map(entry).collect();
        self.list.splice(first..old - last, entries);
        self.uneven = (self.list.len() != new).then_some(new);
    }

    /// Brings the rows around those at `rows`, which are not the ones of the source, in line, if that is a change of these
    /// rows only.
    pub(super) fn align_near(&mut self, source: &(impl ItemSource<K> + ?Sized), rows: &[usize], key: &ExtentKey) {
        let (Some(first), Some(last)) = (rows.iter().min(), rows.iter().max()) else { return };
        let (mut start, mut end) = (*first, last + 1);
        while start > 0 && end - start <= READ_AT_ONCE && self.differs(source, start - 1) {
            start -= 1;
        }
        while end - start <= READ_AT_ONCE && self.differs(source, end) {
            end += 1;
        }
        if end - start <= READ_AT_ONCE {
            self.put(source, start..end, start..end, key);
        }
    }

    /// Whether the entry at position `at` of the list is another one in the source.
    pub(super) fn differs(&self, source: &(impl ItemSource<K> + ?Sized), at: usize) -> bool {
        self.uneven.is_none() && self.list.key_at(at).is_some_and(|key| at >= source.len() || *key != source.key(at))
    }

    /// Gives the list as many rows as the source has, and goes to the row that a move to an unknown key waits for.
    pub(super) fn follow_source(&mut self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey) {
        if self.list.len() != source.len() && self.uneven != Some(source.len()) {
            self.uneven = None;
            self.resize(source, key);
            if self.list.len() != source.len() {
                self.align(source, key, &[]);
            }
        }
        if let Some(sought) = self.list.sought().cloned() {
            self.find(source, &sought);
            self.list.go_to_sought();
        }
    }
}

/// The first of `range` for which `holds` is true, where it is true for all after one; the end of `range` if for none.
fn first_where(range: Range<usize>, holds: impl Fn(usize) -> bool) -> usize {
    let (mut low, mut high) = (range.start, range.end);
    while low < high {
        let middle = low + (high - low) / 2;
        if holds(middle) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    low
}
