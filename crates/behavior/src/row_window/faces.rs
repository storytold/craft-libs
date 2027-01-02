//! What a [`RowWindow`] does about faces that come while it is on screen: a row that is seen keeps its look, and one that waits
//! for a face is not seen before the face is there.

use super::{Placeholder, RowWindow, same_but_faces, stamp};
use crate::extent_cache::{ExtentKey, stable_id};
use crate::item_source::ItemSource;
use crate::list_window::{BuiltRows, Measurement, PlacedRow, RowEntry, WindowRows};
use crate::row_plan::{FacesNow, Reliance};
use std::collections::HashSet;
use std::hash::Hash;
use std::ops::Range;

/// How long, in seconds, a row waits for the faces that are on their way for it, from when it first does: a few fonts that are
/// read one after the other are all there by then, and a person does not take it for a list that hangs.
const WAIT: f64 = 1.0;

/// A row that waits for a face, or did while it was measured with one that came.
#[derive(Clone, Copy, Debug)]
pub(super) struct FaceWait {
    since: f64,
    /// When it waited last.
    last: f64,
}

/// A row that is measured and does not show yet.
#[derive(Clone, Copy, Debug)]
pub(super) struct HeldBack {
    measured: Measurement,
    /// What it was measured by.
    by: ExtentKey,
    /// Whether the list goes on as if it was not there: it has no room. Otherwise a placeholder stands for it.
    is_absent: bool,
    /// When it shows whatever comes.
    until: f64,
    /// Whether it has to be measured anew, and the key for which it was given out for that.
    is_outdated: bool,
    asked: Option<ExtentKey>,
}

/// A row in view that was written again, and that is shown as it was painted before while a face is on its way for its new text.
#[derive(Clone, Copy, Debug)]
pub(super) struct Kept {
    since: f64,
    /// How it was painted.
    extent: f32,
    stamp: u64,
    faces: FacesNow,
    /// Whether the person opened it. Then it has the room of what it shows now, with a placeholder in what is new of it.
    is_opened: bool,
    /// Whether the wait was too long, and it is shown as it is since: it does not wait again for what it still lacks.
    is_over: bool,
}

impl Kept {
    /// The room of the row while it is shown as it was painted, where `new` is its height by what it shows now.
    fn room(&self, new: f32) -> f32 {
        if self.is_opened { new.max(self.extent) } else { self.extent }
    }
}

impl<K: Clone + Eq + Hash> RowWindow<K> {
    /// Whether the row `key` is shown as it was painted last, although it was written again since: a face is on its way for its
    /// new text ([`ItemSource::has_painted`]).
    pub fn shows_earlier(&self, key: &K) -> bool {
        self.kept.get(key).is_some_and(|kept| !kept.is_over)
    }

    /// How the row `row` is in the last frame, if it was seen there by a key that only differs from `key` in the faces.
    fn as_painted(&self, row: &K, key: &ExtentKey, now: f64) -> Option<Kept> {
        let frame = self.frame.as_ref().filter(|frame| frame.key.is_some_and(|by| same_but_faces(&by, key)))?;
        let at = frame.rows.iter().position(|(painted, top, extent)| painted == row && *top < frame.view && top + f64::from(*extent) > 0.0)?;
        let faces = frame.earlier.get(row).copied().unwrap_or(frame.faces);
        Some(Kept { since: now, extent: frame.rows[at].2, stamp: *frame.stamps.get(at)?, faces, is_opened: false, is_over: false })
    }

    /// Whether entry `at`, painted as `kept` says, goes on to be shown so, where it has the height `new` by what it shows now.
    fn keeps(&self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey, at: usize, kept: &Kept, new: &Measurement, now: f64) -> bool {
        !kept.is_over
            && now < kept.since + WAIT
            && kept.stamp != stamp(source.content(at))
            && !self.awaited(source, key, at, new.is_provisional()).is_empty()
            && source.has_painted(at, kept.stamp)
    }

    /// Whether the row `row` at `at`, if it is shown as it was painted, stays just so with what the source has now.
    pub(super) fn stays_kept(&self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey, (at, row): (usize, &PlacedRow<K>), now: f64) -> bool {
        let Some(kept) = self.kept.get(&row.key) else { return false };
        // What it shows by now was measured, and waits for a face.
        self.known(source, at, key).is_ok_and(|new| kept.room(new.extent()) == row.extent && self.keeps(source, key, at, kept, &new, now))
    }

    /// Leaves the row `row` at `at`, which is in view, as it was painted, if it was written again and a face is on its way for
    /// what it shows now, with the height `new`. False if it is shown as it is now.
    pub(super) fn keep_painted(
        &mut self,
        source: &(impl ItemSource<K> + ?Sized),
        key: &ExtentKey,
        (at, row): (usize, &K),
        new: &Measurement,
        now: f64,
    ) -> bool {
        let Some(mut kept) = self.kept.get(row).copied().or_else(|| self.as_painted(row, key, now)) else { return false };
        if self.keeps(source, key, at, &kept, new, now) {
            kept.is_opened |= self.list.is_opening(row);
            self.kept.insert(row.clone(), kept);
            if kept.faces != key.faces {
                self.earlier.insert(row.clone(), kept.faces);
            }
            // It rests on the faces at hand, as all that is seen.
            self.list.set_extent(row, Measurement::new(kept.room(new.extent()), kept.stamp).provisional());
            return true;
        }
        let awaited = self.awaited(source, key, at, new.is_provisional());
        if awaited.is_empty() {
            self.kept.remove(row);
        } else if let Some(kept) = self.kept.get_mut(row) {
            if now >= kept.since + WAIT {
                self.given_up.extend(awaited);
            }
            kept.is_over = true;
        }
        false
    }

    /// The faces the row `key` is to be laid out with in what the last [`arrange`](Self::arrange) gave, where these are not
    /// the ones of [`extent_key`](Self::extent_key): it was on screen when a face came, and is painted as it was until it is
    /// out of view. `None` for every other row.
    pub fn earlier_faces(&self, key: &K) -> Option<FacesNow> {
        match &self.frame {
            // All of a frame that stays is as it was, also rows that were measured anew since.
            Some(frame) if self.is_holding => {
                let faces = frame.earlier.get(key).copied().unwrap_or(frame.faces);
                Some(faces).filter(|faces| self.key.is_some_and(|now| now.faces != *faces))
            }
            _ => self.earlier.get(key).copied(),
        }
    }

    /// The keys of the rows that were seen in the last frame.
    fn seen(&self) -> impl Iterator<Item = &K> {
        let view = self.frame.as_ref().map_or(0.0, |frame| frame.view);
        let shows = move |row: &&(K, f64, f32)| row.1 < view && row.1 + f64::from(row.2) > 0.0;
        self.frame.iter().flat_map(|frame| &frame.rows).filter(shows).map(|(key, ..)| key)
    }

    /// Other faces are at hand now, by `key`. The rows that rest on them are measured again, but for those that are seen.
    pub(super) fn take_faces(&mut self, before: &ExtentKey, key: &ExtentKey) {
        if before.faces.loaded == key.faces.loaded && before.faces.keep(Reliance::Open, &key.faces) {
            // More are to come, and none has yet.
            return;
        }
        let seen: Vec<RowEntry<K>> = self.seen().filter_map(|key| self.list.entry(key)).collect();
        for list in std::iter::once(&mut self.list).chain(&mut self.before) {
            if before.faces.keep(Reliance::Loaded, &key.faces) { list.mark_provisional_pending() } else { list.mark_all_as_wide() }
        }
        for row in seen {
            if let Some(measured) = row.measurement().filter(|_| self.list.stamp(row.key()).is_none()) {
                self.earlier.entry(row.key().clone()).or_insert(before.faces);
                self.list.set_extent(row.key(), measured);
            }
        }
    }

    /// Lets go of the looks of rows that are not built any more: they are measured with the faces at hand.
    pub(super) fn let_go(&mut self) {
        if !self.kept.is_empty() {
            let seen: HashSet<K> = self.seen().cloned().collect();
            self.kept.retain(|row, _| seen.contains(row));
        }
        let (Some(frame), Some(key)) = (&self.frame, &self.key) else { return };
        if self.earlier.is_empty() {
            return;
        }
        let built: HashSet<&K> = frame.rows.iter().map(|(key, ..)| key).collect();
        let gone: Vec<K> = self.earlier.keys().filter(|key| !built.contains(key)).cloned().collect();
        self.earlier.retain(|row, faces| built.contains(row) && *faces != key.faces);
        self.list.mark_pending(&gone);
    }

    /// The faces on their way for a text of entry `at`, whose height rests on one that is missing if `is_provisional`, but for
    /// those that were waited for too long.
    fn awaited(&self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey, at: usize, is_provisional: bool) -> Vec<u64> {
        let mut awaited: Vec<u64> = if is_provisional {
            source.awaited_faces(at).iter().collect()
        } else {
            // Its height is that with the faces that are to come next.
            let comes = key.faces.loaded < key.faces.coming
                && source.content(at).and_then(|content| self.memory.find(content, key)).is_some_and(|found| found.reliance == Reliance::Loaded);
            let number = || stable_id([&b"shelf"[..], &key.faces.shelf.to_le_bytes(), &key.faces.coming.to_le_bytes()]);
            comes.then(number).into_iter().collect()
        };
        awaited.retain(|face| !self.given_up.contains(face));
        awaited
    }

    /// Gives the rows that were as if they were not there their room again, before the list is brought in line with the source.
    pub(super) fn make_room(&mut self) {
        for (row, held) in self.held_back.iter_mut().filter(|(_, held)| held.is_absent) {
            // One that was marked shows something else.
            held.is_outdated |= self.list.stamp(row) != Some(held.measured.stamp());
            self.list.set_extent(row, held.measured);
        }
    }

    /// Gives the rows that were held back in the last frame the heights of now, as far as that can be done: what is held back
    /// now is found out anew ([`hold_back`](Self::hold_back)). Gives the rows that only their items measure.
    pub(super) fn give_back(&mut self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey, now: f64) -> Vec<usize> {
        let mut rows: Vec<(usize, K, HeldBack)> = Vec::new();
        for (row, held) in std::mem::take(&mut self.held_back) {
            rows.extend(self.list.index_of(&row).filter(|at| *at < source.len()).map(|at| (at, row, held)));
        }
        rows.sort_by_key(|(at, ..)| *at);
        let (mut unmeasured, mut stays) = (Vec::new(), false);
        for (at, row, held) in rows {
            if !held.is_absent && self.list.stamp(&row).is_some() {
                continue;
            }
            let (content, is_there) = (stamp(source.content(at)), !self.differs(source, at));
            let is_fixed = !held.measured.is_provisional();
            let holds = is_there
                && !held.is_outdated
                && [content, !content].contains(&held.measured.stamp())
                && (held.by == *key || (is_fixed && same_but_faces(&held.by, key) && held.by.faces.keep(Reliance::Loaded, &key.faces)));
            let mut measured = if holds { Some(held.measured) } else { self.known(source, at, key).ok().filter(|_| is_there) };
            if measured.is_none() && held.is_absent && is_there && !source.is_slow(at) {
                measured = source.measure_extent(at, key).map(|extent| self.remember(source.content(at), key, extent));
                if measured.is_none() {
                    unmeasured.push(at);
                }
            }
            match measured.filter(|_| !stays) {
                Some(measured) => drop(self.list.set_extent(&row, measured)),
                // None after it shows before it does.
                None if held.is_absent && now < held.until => {
                    stays = true;
                    self.list.set_extent(&row, Measurement::new(0.0, measured.unwrap_or(held.measured).stamp()));
                    let held = match measured {
                        Some(measured) => HeldBack { measured, by: *key, is_outdated: false, ..held },
                        None => HeldBack { is_outdated: true, ..held },
                    };
                    self.held_back.insert(row, held);
                }
                // While it was held back it was not given out, and passed over if it was its turn.
                None => self.list.mark_pending([&row]),
            }
        }
        unmeasured
    }

    /// Holds back the rows that would be seen for the first time while a face is on its way for them, each for a second at most.
    /// Nothing that is seen waits for that, gives way to it or moves by it. True if rows are as if they were not there, so that
    /// others can have come into view.
    pub(super) fn hold_back(&mut self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey, now: f64) -> bool {
        // One that waited long ago was not in view since.
        self.waits.retain(|_, wait| now <= wait.last + WAIT);
        self.covered.clear();
        let in_view = self.rows_in_view();
        let seen: HashSet<K> = self.seen().cloned().collect();
        let mut waiting: Vec<(usize, Vec<u64>, f64)> = Vec::new();
        for (nth, row) in in_view.iter().enumerate().filter(|(_, row)| !seen.contains(*row)) {
            let Some(at) = self.list.index_of(row).filter(|at| *at < source.len()) else { continue };
            let is_provisional = self.list.entry(row).and_then(|entry| entry.measurement()).is_some_and(|measured| measured.is_provisional());
            let faces = self.awaited(source, key, at, is_provisional);
            if faces.is_empty() {
                continue;
            }
            let wait = self.waits.entry(row.clone()).or_insert(FaceWait { since: now, last: now });
            wait.last = now;
            if now >= wait.since + WAIT {
                self.given_up.extend(faces);
            } else {
                waiting.push((nth, faces, wait.since));
            }
        }
        // None waits for what another one waited for too long.
        waiting.retain(|(_, faces, _)| faces.iter().any(|face| !self.given_up.contains(face)));
        if waiting.is_empty() {
            return false;
        }

        let (mut absent, mut with_placeholder) = (Vec::new(), Vec::new());
        let mut from = 0;
        for run in in_view.chunk_by(|a, b| seen.contains(a) == seen.contains(b)) {
            let waits: Vec<(usize, f64)> =
                waiting.iter().filter_map(|(nth, _, since)| Some((nth.checked_sub(from).filter(|nth| *nth < run.len())?, *since))).collect();
            from += run.len();
            let (Some(&(first, since)), Some(&(last, _))) = (waits.first(), waits.last()) else { continue };
            let until = since + WAIT;
            let rows = |rows: Range<usize>| run.get(rows).unwrap_or_default().to_vec();
            let waiting: Vec<K> = waits.iter().filter_map(|(nth, _)| run.get(*nth).cloned()).collect();
            match self.way_to_wait(run, &seen) {
                Waits::Covered => self.covered.extend(waiting),
                Waits::Absent => absent.push((rows(first..run.len()), until)),
                // With all that is past one of them, from the rows that are seen.
                Waits::Placeholder { is_after } => {
                    let past = if is_after { rows(first..run.len()) } else { rows(0..last + 1) };
                    with_placeholder.push((waiting, past, until));
                }
            }
        }
        for (waiting, _, until) in &with_placeholder {
            waiting.iter().for_each(|row| self.hold(row, key, (false, *until)));
        }
        if !with_placeholder.is_empty() {
            let still: HashSet<K> = self.rows_in_view().into_iter().collect();
            if in_view.iter().any(|row| seen.contains(row) && !still.contains(row)) {
                // A row that is seen does not give way: they come later, as rows that are added.
                for (waiting, past, until) in with_placeholder {
                    for row in &waiting {
                        if let Some(held) = self.held_back.remove(row) {
                            self.list.set_extent(row, held.measured);
                        }
                    }
                    absent.push((past, until));
                }
            }
        }
        for (rows, until) in &absent {
            rows.iter().for_each(|row| self.hold(row, key, (true, *until)));
        }
        !absent.is_empty()
    }

    /// How the rows `run`, which lie together and of which some wait, are held back. `seen` are the rows of the last frame.
    fn way_to_wait(&self, run: &[K], seen: &HashSet<K>) -> Waits {
        let places = || seen.iter().filter_map(|row| self.list.index_of(row));
        let at = run.first().and_then(|row| self.list.index_of(row)).unwrap_or(0);
        let (is_after, is_before) = (places().any(|seen| seen < at), places().any(|seen| seen > at));
        let was = |rows: &HashSet<K>| run.iter().any(|row| rows.contains(row));
        let frame = self.frame.as_ref();
        // The person sees that something comes of a press. What comes beside a live row does not.
        let is_by_itself = || self.list.is_any_live(run.iter().chain(self.list.key_at(at + run.len())));
        let is_opened = at.checked_sub(1).and_then(|at| self.list.key_at(at)).is_some_and(|row| self.list.is_opening_after(row)) && !is_by_itself();
        if is_opened || frame.is_some_and(|frame| was(&frame.covered)) {
            return Waits::Covered;
        }
        // Where a placeholder stood it stays.
        let can_be_absent = frame.is_none_or(|frame| !frame.has_placeholders || was(&frame.absent));
        if is_after && can_be_absent && (is_before || self.list.follows_end()) { Waits::Absent } else { Waits::Placeholder { is_after } }
    }

    /// The rows in view whose places are known.
    fn rows_in_view(&self) -> Vec<K> {
        let rows = match self.list.window() {
            WindowRows::Ready { rows, .. } | WindowRows::NotReady { known: rows, .. } => rows.rows,
        };
        let view = self.list.view();
        let shows = |row: &PlacedRow<K>| row.top < view && row.top + f64::from(row.extent) > 0.0;
        rows.into_iter().filter(shows).map(|row| row.key).collect()
    }

    /// Holds back the row `row` until `until`, as if it was not there or with a placeholder.
    fn hold(&mut self, row: &K, key: &ExtentKey, (is_absent, until): (bool, f64)) {
        let Some(measured) = self.list.entry(row).and_then(|entry| entry.measurement()) else { return };
        if is_absent {
            self.list.set_extent(row, Measurement::new(0.0, measured.stamp()));
        } else {
            self.list.mark_pending([row]);
        }
        self.held_back.insert(row.clone(), HeldBack { measured, by: *key, is_absent, until, is_outdated: false, asked: None });
    }

    /// Keeps the row that the person acted on in place while it, or a row that came right after it, waits.
    pub(super) fn await_opened(&mut self) {
        let Some(held) = self.list.held_row().cloned() else { return };
        let Some(at) = self.list.index_of(&held) else { return };
        let is_next = |row: &K| self.list.index_of(row) == Some(at + 1);
        if self.shows_earlier(&held) || self.covered.iter().chain(self.held_back.keys()).any(is_next) {
            self.list.await_change();
        }
    }

    /// `built` is on screen: its rows in view do not wait any more, but for those that a placeholder covers. One that is only
    /// built, as it was scrolled out while it waited, goes on with its wait.
    pub(super) fn waited_for_faces(&mut self, built: &BuiltRows<K>) {
        let view = self.list.view();
        let shows = |row: &&PlacedRow<K>| row.top < view && row.top + f64::from(row.extent) > 0.0 && !self.covered.contains(&row.key);
        for row in built.rows.iter().filter(shows) {
            self.waits.remove(&row.key);
        }
    }

    /// When a row that waits for a face is shown without it.
    pub(super) fn face_wait_ends(&self) -> Option<f64> {
        let kept = self.kept.values().filter(|kept| !kept.is_over).map(|kept| kept.since + WAIT);
        let covered = self.covered.iter().filter_map(|row| self.waits.get(row)).map(|wait| wait.since + WAIT);
        kept.chain(covered).chain(self.held_back.values().map(|held| held.until)).reduce(f64::min)
    }

    /// Whether a placeholder stands for a row only because that waits for a face.
    pub(super) fn has_placeholder_for_faces(&self) -> bool {
        self.held_back.values().any(|held| !held.is_absent)
    }

    /// Whether the row `key` is measured and waits for a face, or for a row that does.
    pub(super) fn is_held_back(&self, key: &K) -> bool {
        self.held_back.contains_key(key)
    }

    /// The rows that are as if they were not there.
    pub(super) fn absent(&self) -> HashSet<K> {
        self.held_back.iter().filter(|(_, held)| held.is_absent).map(|(row, _)| row.clone()).collect()
    }

    /// Up to `most` of the rows that are as if they were not there and that are to be measured by `key`. Each is given once.
    pub(super) fn absent_to_measure(&mut self, key: &ExtentKey, most: usize) -> Vec<K> {
        let waits = self.held_back.iter_mut().filter(|(_, held)| held.is_absent && held.is_outdated && held.asked != Some(*key));
        let given = waits.take(most).map(|(row, held)| {
            held.asked = Some(*key);
            row.clone()
        });
        given.collect()
    }

    /// The row `row` has the height `measured`, by `key`. False if the list goes on with it, and is to know.
    pub(super) fn set_absent(&mut self, row: &K, measured: Measurement, key: &ExtentKey) -> bool {
        let Some(held) = self.held_back.get_mut(row).filter(|held| held.is_absent) else { return false };
        // The list knows it as measured for that, without room.
        self.list.set_extent(row, Measurement::new(0.0, measured.stamp()));
        *held = HeldBack { measured, by: *key, is_outdated: false, asked: None, ..*held };
        true
    }

    /// The parts of `built` that the person opened and that wait for a face.
    pub(super) fn opened(&self, built: &BuiltRows<K>) -> Vec<Placeholder> {
        let room = |row: &PlacedRow<K>| {
            let kept = || self.kept.get(&row.key).filter(|kept| !kept.is_over && kept.is_opened).map(|kept| kept.extent);
            let shown = if self.covered.contains(&row.key) { 0.0 } else { kept()? };
            let at = self.list.index_of(&row.key)?;
            Some(Placeholder { at, top: row.top + f64::from(shown), extent: row.extent - shown }).filter(|room| room.extent > 0.0)
        };
        built.rows.iter().filter_map(room).collect()
    }
}

/// How rows wait for a face.
#[derive(Clone, Copy, Debug)]
enum Waits {
    /// As if they were not there: they come when they are ready, as rows that are added then.
    Absent,
    /// With a placeholder in the room that they will have, where the rows after them make that room now.
    Covered,
    /// With a placeholder, and all that is past them. Whether they come after the rows that are seen.
    Placeholder { is_after: bool },
}
