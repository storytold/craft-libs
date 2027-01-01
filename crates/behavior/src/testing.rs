//! Helpers for the tests of code that builds on this crate.

use crate::extent_cache::{ExtentKey, MeasuredExtent};
use crate::item_source::ItemSource;
use crate::list_window::{BuiltRows, PlacedRow};
use crate::row_plan::{MeasureId, TextExtent, TextMeasure, TextSpec, TextWrap, is_line_break};
use crate::row_window::RowWindow;
use std::collections::HashMap;
use std::hash::Hash;
use std::ops::Range;

/// A [`TextMeasure`] without fonts: every character is as wide as every other, and a line breaks after any of them. It ends
/// a line where the text engine does, also at a lone `\r`, a vertical tab, a form feed, U+0085, U+2028 and U+2029. The role,
/// the case and the style of a span change nothing; the scale of a text makes its characters wider and its lines higher, and
/// its line spacing makes the lines higher.
#[derive(Clone, Debug)]
pub struct MonospaceMeasure {
    /// The width of a character.
    pub char_width: f32,
    /// The height of a line at a scale and a spacing of 1.
    pub line_height: f32,
    /// How many texts were measured so far.
    pub calls: usize,
    /// What [`TextMeasure::identity`] gives.
    pub id: MeasureId,
}

impl MonospaceMeasure {
    /// A measure of characters `char_width` wide in lines `line_height` high.
    pub const fn new(char_width: f32, line_height: f32) -> Self {
        MonospaceMeasure { char_width, line_height, calls: 0, id: MeasureId(0) }
    }
}

impl TextMeasure for MonospaceMeasure {
    fn measure(&mut self, text: &TextSpec, width: f32) -> TextExtent {
        self.calls += 1;
        let whole: String = text.spans.iter().map(|span| span.text.as_str()).collect();
        let char_width = self.char_width * text.scale;
        let (room, most_lines) = match text.wrap {
            TextWrap::Wrap => (width, usize::MAX),
            TextWrap::Clamp(lines) => (width, usize::from(lines.max(1))),
            TextWrap::Elide => (width, 1),
            TextWrap::Line => (f32::INFINITY, usize::MAX),
        };
        // A cast holds the number within its range.
        let to_a_line = ((room / char_width).floor() as usize).max(1);
        let (mut lines, mut longest) = (0_usize, 0);
        for paragraph in whole.split('\n') {
            // A line break other than `\n` is a character of the line it ends, and starts no line where it ends the text.
            let mut forced = paragraph.split_inclusive(is_line_break).map(|line| line.chars().count()).peekable();
            lines += usize::from(forced.peek().is_none());
            for characters in forced {
                lines += characters.div_ceil(to_a_line).max(1);
                longest = longest.max(characters.min(to_a_line));
            }
        }
        let spacing = text.line_spacing.filter(|spacing| spacing.is_finite() && *spacing > 0.0).unwrap_or(1.0);
        TextExtent::uniform(longest as f32 * char_width, self.line_height * text.scale * spacing, lines.min(most_lines))
    }

    fn identity(&self) -> Option<MeasureId> {
        Some(self.id)
    }
}

/// Gives heights to up to `most` rows that `window` asks for, as `measure` finds them by the row's position in `source` and
/// what it is laid out by: a worker that answers at once. How many it measured.
pub fn measure_rows<K: Clone + Eq + Hash, M: Into<MeasuredExtent>>(
    window: &mut RowWindow<K>,
    source: &(impl ItemSource<K> + ?Sized),
    most: usize,
    mut measure: impl FnMut(usize, &ExtentKey) -> M,
) -> usize {
    let Some(work) = window.take_work(source, most) else { return 0 };
    for row in &work.rows {
        window.answer(&work, row, measure(row.at, &work.extent_key));
    }
    work.rows.len()
}

/// The rows a collection painted, for [`moved_rows`]: each with its top edge from the view's top edge and its height, from
/// position `first` on with none between them left out.
pub fn painted_rows<K>(first: usize, rows: impl IntoIterator<Item = (K, f64, f32)>) -> BuiltRows<K> {
    let rows: Vec<PlacedRow<K>> = rows.into_iter().map(|(key, top, extent)| PlacedRow { key, top, extent, stamp: 0 }).collect();
    BuiltRows { range: first..first + rows.len(), rows }
}

/// Every row in the part `area` of the view that is in both frames and has another top edge or another height in the second, of
/// frames between which nothing happened that a person did or that the rows show: there must be none. A font that comes, an
/// answer of a worker and rows that are measured out of view are nothing of the kind. Where rows changed or the person
/// scrolled, [`moved_rows`] says which rows had to stay.
pub fn changed_rows<K: Clone + Eq + Hash>(before: &BuiltRows<K>, after: &BuiltRows<K>, area: Range<f64>) -> Vec<K> {
    let now: HashMap<&K, &PlacedRow<K>> = after.rows.iter().map(|row| (&row.key, row)).collect();
    let is_seen = |row: &PlacedRow<K>| row.top < area.end && row.top + f64::from(row.extent) > area.start;
    let changed = |old: &&PlacedRow<K>| {
        now.get(&old.key).is_some_and(|new| (is_seen(old) || is_seen(new)) && ((new.top - old.top).abs() > 1e-3 || new.extent != old.extent))
    };
    before.rows.iter().filter(changed).map(|row| row.key.clone()).collect()
}

/// The rows that moved although a [`ListWindow`](crate::ListWindow) promises they do not, by the windows painted `before`
/// and `after` changes of the list that the person did not make: what a collection drawn from one checks. `area` is the part
/// of the view between the insets `before`, from the view's top edge.
///
/// The row that covered the largest part of the area, of those in both, must have kept its top; or, where its top was above
/// the area, the fraction of it that is at the area's top edge. If it would then be all above the area, the row that covered
/// the next largest part must have. So must have, exactly, the rows around it as far as nothing changed: up to a row of
/// another extent, or other rows between two of them. Where the held row may be one that was not built, because it is past
/// the view now or folded to nothing, no row is reported.
///
/// Rows past one of another extent are not reported, as they must give way to it: use [`changed_rows`] where no row had a
/// reason to change.
///
/// Leave out changes while the list stays at its start or follows its end, those that bring the view to an end of the
/// content, which may move it, and changes of the insets together with the extents. After several changes of the width or
/// the view in a row compare with what was painted before the first of them, as that row is held through all.
pub fn moved_rows<K: Clone + Eq + Hash>(before: &BuiltRows<K>, after: &BuiltRows<K>, area: Range<f64>) -> Vec<K> {
    let now: HashMap<&K, usize> = after.rows.iter().enumerate().map(|(at, row)| (&row.key, at)).collect();
    let bottom = |row: &PlacedRow<K>| row.top + f64::from(row.extent);
    let covers = |row: &PlacedRow<K>| bottom(row).min(area.end) - row.top.max(area.start);
    let mut ranked: Vec<(usize, &PlacedRow<K>)> = before.rows.iter().enumerate().filter(|(_, row)| covers(row) > 0.0).collect();
    ranked.sort_by(|a, b| covers(b.1).total_cmp(&covers(a.1)));

    let built_to = after.rows.last().map_or(f64::NEG_INFINITY, bottom);
    let folds = after.range.len() > after.rows.len();
    let mut held = None;
    for (at, old) in ranked {
        let into = area.start - old.top;
        let Some((new_at, new)) = now.get(&old.key).and_then(|&new_at| Some((new_at, after.rows.get(new_at)?))) else {
            let is_folded = folds && after.rows.iter().any(|row| row.top == old.top || bottom(row) == old.top);
            if into <= 0.0 && (built_to <= old.top || is_folded) {
                return Vec::new();
            }
            continue;
        };
        let same_part = into > 0.0 && (into / f64::from(old.extent) - (area.start - new.top) / f64::from(new.extent)).abs() < 1e-6;
        if into <= 0.0 || same_part || f64::from(new.extent) > into {
            held = Some((at, new_at));
            break;
        }
    }
    let Some((at, new_at)) = held else { return Vec::new() };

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
    // Those before the held row end where it starts, which is elsewhere if it keeps its fraction at the area's top edge.
    let went = before.rows.get(at).zip(after.rows.get(new_at)).filter(|_| moved.is_empty()).map_or(0.0, |(old, new)| new.top - old.top);
    for (old, new) in before.rows.iter().take(at).rev().zip(after.rows.iter().take(new_at).rev()) {
        if old.key != new.key || old.extent != new.extent {
            break;
        }
        if (new.top - old.top - went).abs() > if went == 0.0 { 0.0 } else { 1e-6 } {
            moved.push(old.key.clone());
        }
    }
    moved
}
