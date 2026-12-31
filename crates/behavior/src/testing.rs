//! Helpers for the tests of code that builds on this crate.

use crate::list_window::{BuiltRows, PlacedRow};
use std::collections::HashMap;
use std::hash::Hash;
use std::ops::Range;

/// The rows that moved although a [`ListWindow`](crate::ListWindow) promises they do not, by the windows painted `before`
/// and `after` changes of the list that the person did not make: what a collection drawn from one checks. `area` is the part
/// of the view between the insets, from the view's top edge.
///
/// The row that covered the largest part of the area, of those in both, must have kept its top; or, where its top was above
/// the area, the fraction of it that is at the area's top edge. So must have, exactly, the rows around it as far as nothing
/// changed: up to a row of another extent, or other rows between two of them. Leave out changes while the list stays at its
/// start or follows its end, and those that bring the view to an end of the content, which may move it.
pub fn moved_rows<K: Clone + Eq + Hash>(before: &BuiltRows<K>, after: &BuiltRows<K>, area: Range<f64>) -> Vec<K> {
    let now: HashMap<&K, usize> = after.rows.iter().enumerate().map(|(at, row)| (&row.key, at)).collect();
    let covers = |row: &PlacedRow<K>| (row.top + f64::from(row.extent)).min(area.end) - row.top.max(area.start);
    let mut held: Option<(f64, usize, usize)> = None;
    for (at, row) in before.rows.iter().enumerate() {
        let most = held.map_or(0.0, |held| held.0);
        if covers(row) > most
            && let Some(&new_at) = now.get(&row.key)
        {
            held = Some((covers(row), at, new_at));
        }
    }
    let Some((_, at, new_at)) = held else { return Vec::new() };

    let mut moved = Vec::new();
    for (nth, (old, new)) in before.rows.iter().skip(at).zip(after.rows.iter().skip(new_at)).enumerate() {
        let (into, new_into) = (area.start - old.top, area.start - new.top);
        let same_part = into > 0.0 && (into / f64::from(old.extent) - new_into / f64::from(new.extent)).abs() < 1e-6;
        if old.key != new.key {
            break;
        }
        if old.top != new.top && !(nth == 0 && same_part) {
            moved.push(old.key.clone());
        }
        if old.extent != new.extent {
            break;
        }
    }
    for (old, new) in before.rows.iter().take(at).rev().zip(after.rows.iter().take(new_at).rev()) {
        if old.key != new.key || old.extent != new.extent {
            break;
        }
        if old.top != new.top {
            moved.push(old.key.clone());
        }
    }
    moved
}
