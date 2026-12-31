//! Helpers for the tests of code that builds on this crate.

use crate::list_window::BuiltRows;
use std::collections::HashMap;
use std::hash::Hash;
use std::ops::Range;

/// The rows that moved although a [`ListWindow`](crate::ListWindow) promises they do not, by the windows painted `before`
/// and `after` changes of the list that the person did not make: what a collection drawn from one checks. `area` is the part
/// of the view between the insets, from the view's top edge.
///
/// Of the rows in both, the first whose top was in `area` must keep it exactly, and so must each one after it down to
/// the first change: a row of another extent, or other rows between two of them. Leave out changes while the list follows
/// its end, and those that bring the view to an end of the content, which may move it.
pub fn moved_rows<K: Clone + Eq + Hash>(before: &BuiltRows<K>, after: &BuiltRows<K>, area: Range<f64>) -> Vec<K> {
    let now: HashMap<&K, usize> = after.rows.iter().enumerate().map(|(at, row)| (&row.key, at)).collect();
    let mut last = None;
    let mut moved = Vec::new();
    for (at, row) in before.rows.iter().enumerate().filter(|(_, row)| area.contains(&row.top)) {
        let Some((new_at, new)) = now.get(&row.key).and_then(|&new_at| Some((new_at, after.rows.get(new_at)?))) else { continue };
        if last.is_some_and(|last| last != (at, new_at)) {
            break;
        }
        if new.top != row.top {
            moved.push(row.key.clone());
        }
        if new.extent != row.extent {
            break;
        }
        last = Some((at + 1, new_at + 1));
    }
    moved
}
