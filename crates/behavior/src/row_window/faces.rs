//! What a [`RowWindow`] does about faces that come while it is on screen: a row that is seen keeps its look, and one that waits
//! for a face is not seen before the face is there.

use super::{RowWindow, same_but_faces, stamp};
use crate::extent_cache::ExtentKey;
use crate::item_source::ItemSource;
use crate::list_window::{Measurement, PlacedRow, RowEntry, WindowRows};
use crate::row_plan::{FacesNow, Reliance};
use std::collections::HashSet;
use std::hash::Hash;

/// How long, in seconds, rows wait for the faces that are on their way for them, from the first of these on: a few fonts that
/// are read one after the other are all there by then, and a person does not take it for a list that hangs.
pub(super) const WAIT: f64 = 1.0;

/// Rows that are measured and do not show yet, as a face is on its way for one of them. It goes on from one face to the next,
/// also while rows are measured with the one that came.
#[derive(Clone, Debug)]
pub(super) struct FaceWait<K> {
    since: f64,
    /// When rows waited last.
    last: f64,
    /// What they were measured by.
    key: ExtentKey,
    rows: Vec<RowEntry<K>>,
}

/// A row in view that was written again, and that is shown as it was painted before while a face is on its way for its new text.
#[derive(Clone, Copy, Debug)]
pub(super) struct Kept {
    since: f64,
    /// How it was painted.
    extent: f32,
    stamp: u64,
    faces: FacesNow,
    /// Whether the wait was too long, and it is shown as it is since: it does not wait again for what it still lacks.
    is_over: bool,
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
        Some(Kept { since: now, extent: frame.rows[at].2, stamp: *frame.stamps.get(at)?, faces, is_over: false })
    }

    /// Whether entry `at`, painted as `kept` says, goes on to be shown so, where it has the height `new` by what it shows now.
    pub(super) fn keeps(&self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey, at: usize, kept: &Kept, new: &Measurement, now: f64) -> bool {
        !kept.is_over
            && now < kept.since + WAIT
            && kept.stamp != stamp(source.content(at))
            && self.awaits(source, key, at, new.is_provisional())
            && source.has_painted(at, kept.stamp)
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
        let Some(kept) = self.kept.get(row).copied().or_else(|| self.as_painted(row, key, now)) else { return false };
        if self.keeps(source, key, at, &kept, new, now) {
            self.kept.insert(row.clone(), kept);
            if kept.faces != key.faces {
                self.earlier.insert(row.clone(), kept.faces);
            }
            // It rests on the faces at hand, as all that is seen.
            self.list.set_extent(row, Measurement::new(kept.extent, kept.stamp).provisional());
            return true;
        }
        if !self.awaits(source, key, at, new.is_provisional()) {
            self.kept.remove(row);
        } else if let Some(kept) = self.kept.get_mut(row) {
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

    /// Gives the rows that waited in the last frame their heights again, where these are still theirs.
    pub(super) fn go_on(&mut self, key: &ExtentKey) {
        let Some(wait) = &mut self.waits_for_face else { return };
        let (measured_by, rows) = (wait.key, std::mem::take(&mut wait.rows));
        for row in rows {
            let is_fixed = row.measurement().is_some_and(|measured| !measured.is_provisional());
            let holds =
                measured_by == *key || (is_fixed && same_but_faces(&measured_by, key) && measured_by.faces.keep(Reliance::Loaded, &key.faces));
            if self.list.stamp(row.key()).is_some() {
                continue;
            }
            match row.measurement().filter(|_| holds) {
                Some(measured) => drop(self.list.set_extent(row.key(), measured)),
                // While it was held back it was not given out, and passed over if it was its turn.
                None => self.list.mark_pending([row.key()]),
            }
        }
    }

    /// Whether the row `row`, which was not seen yet, has a text that a face is on its way for.
    fn awaits_face(&self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey, row: &K) -> bool {
        let Some(at) = self.list.index_of(row).filter(|at| *at < source.len()) else { return false };
        self.awaits(source, key, at, self.list.entry(row).and_then(|entry| entry.measurement()).is_some_and(|measured| measured.is_provisional()))
    }

    /// Whether a face is on its way for a text of entry `at`, whose height rests on one that is missing if `is_provisional`.
    fn awaits(&self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey, at: usize, is_provisional: bool) -> bool {
        if is_provisional {
            return source.awaits_faces(at);
        }
        // Its height is that with the faces that are to come next.
        key.faces.loaded < key.faces.coming
            && source.content(at).and_then(|content| self.memory.find(content, key)).is_some_and(|found| found.reliance == Reliance::Loaded)
    }

    /// Holds back the rows that would be seen for the first time while a face is on its way for one of them, and those past
    /// it, which would move when it is measured again. Rows that are seen never give way to that, and it is only for a moment.
    pub(super) fn wait_for_faces(&mut self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey, now: f64) {
        // One that ended long ago, while rows were measured all the time, says nothing of the faces of now.
        self.waits_for_face.take_if(|wait| now > wait.last + WAIT);
        let since = self.waits_for_face.as_ref().map_or(now, |wait| wait.since);
        // Also when the rows are arranged again before a frame shows them.
        if now >= since + WAIT {
            return;
        }
        let WindowRows::Ready { rows, .. } = self.list.window() else { return };
        let view = self.list.view();
        let shows = |row: &&PlacedRow<K>| row.top < view && row.top + f64::from(row.extent) > 0.0;
        let in_view: Vec<K> = rows.rows.iter().filter(shows).map(|row| row.key.clone()).collect();
        let seen: HashSet<&K> = self.seen().collect();
        let is_new: Vec<bool> = in_view.iter().map(|row| !seen.contains(row)).collect();
        let waits: Vec<bool> = in_view.iter().zip(&is_new).map(|(row, is_new)| *is_new && self.awaits_face(source, key, row)).collect();
        if !waits.contains(&true) {
            self.waits_for_face = None;
            return;
        }
        // Before the first row that is seen, all up to the last one that waits; after it, all from the first one on.
        let stays = is_new.iter().position(|is_new| !is_new);
        let is_past_one = |at: usize| match stays {
            Some(stays) if at < stays => waits[at..stays].contains(&true),
            Some(stays) => waits[stays..=at].contains(&true),
            None => true,
        };
        let held = in_view.iter().enumerate().filter(|(at, _)| is_new[*at] && is_past_one(*at));
        let held: Vec<K> = held.map(|(_, row)| row.clone()).collect();
        let stay: Vec<K> = in_view.iter().filter(|row| seen.contains(row)).cloned().collect();
        let rows: Vec<RowEntry<K>> = held.iter().filter_map(|row| self.list.entry(row)).collect();
        self.list.mark_pending(&held);
        self.waits_for_face = Some(FaceWait { since, last: now, key: *key, rows });
        if let WindowRows::NotReady { known, moved, last_shows, .. } = self.list.window() {
            let since = self.waits_since.unwrap_or(now);
            let is_held = self.frame.as_ref().is_some_and(|frame| !frame.rows.is_empty())
                && self.holds_until(since, moved, now).is_some()
                && (!moved || (known.rows.is_empty() && last_shows));
            let all_stay = stay.iter().all(|row| known.rows.iter().any(|known| known.key == *row));
            if !is_held && !all_stay {
                self.go_on(key);
                self.waits_for_face = Some(FaceWait { since: f64::NEG_INFINITY, last: now, key: *key, rows: Vec::new() });
            }
        }
    }

    /// A frame is on screen that shows every row in view if `is_whole`: none waits any more then.
    pub(super) fn waited_for_faces(&mut self, is_whole: bool) {
        self.waits_for_face.take_if(|wait| wait.rows.is_empty() && (is_whole || wait.since == f64::NEG_INFINITY));
    }

    /// When the wait ends that goes on, also while none waits as the rows are measured with a face that came.
    pub(super) fn face_wait(&self) -> Option<f64> {
        self.waits_for_face.as_ref().map(|wait| wait.since + WAIT)
    }

    /// When rows that wait for a face are shown without it.
    pub(super) fn face_wait_ends(&self) -> Option<f64> {
        let new = self.waits_for_face.as_ref().filter(|wait| !wait.rows.is_empty()).map(|wait| wait.since);
        let kept = self.kept.values().filter(|kept| !kept.is_over).map(|kept| kept.since);
        kept.chain(new).reduce(f64::min).map(|since| since + WAIT)
    }

    /// Whether the row `key` has its height and waits for a face.
    pub(super) fn is_held_back(&self, key: &K) -> bool {
        self.waits_for_face.as_ref().is_some_and(|wait| wait.rows.iter().any(|row| row.key() == key))
    }
}
