//! The chart specification and its JSON form.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::axes::Axes;
use crate::format::{NumberFormat, NumberFormatWire, de_pct};
use crate::line::LineStyle;
use crate::points::Markers;
use crate::waterfall::{StepRole, Waterfall, WaterfallColors};
use crate::{Backdrop, ColorSpec, SPEC_VERSION};

/// Everything needed to lay out one chart. The apps store it with the chart they draw from it.
///
/// Deserialising checks `v`: any version other than [`SPEC_VERSION`] is rejected with an error
/// that names both versions. Missing optional fields take their defaults; a missing
/// `labels.segments` or `labels.percent` defaults from `kind` (see [`LabelOptions`]).
///
/// JSON keys this build does not know are kept in `extra` (here and in [`DataTable`],
/// [`Series`], [`LabelOptions`] and [`StyleRef`]) and written back on save, so re-saving a spec
/// from a newer build loses nothing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", try_from = "ChartSpecWire")]
pub struct ChartSpec {
    /// Schema version; must be [`SPEC_VERSION`].
    pub v: u32,
    /// Chart kind.
    pub kind: Kind,
    /// Categories × series values.
    pub data: DataTable,
    /// The order of the segments in each stack. Default: [`SegmentOrder::Sheet`], series 0 at
    /// the top of a column and at the left of a bar. JSON `segmentOrder`, left out when it is the
    /// default.
    #[serde(default, skip_serializing_if = "SegmentOrder::is_default")]
    pub segment_order: SegmentOrder,
    /// Extra elements drawn on the chart. Default: none.
    pub decorations: Vec<Decoration>,
    /// Label options. Default: [`LabelOptions::for_kind`].
    pub labels: LabelOptions,
    /// Theme colour slots by series index. Default: accent1..accent6 cycling.
    pub style: StyleRef,
    /// Which way the bars run, for the waterfalls and the line chart, which have no bar kinds of
    /// their own; a line chart's lines run down the page as bars. `None` (the default) is the
    /// kind's own way: columns, except for the `*Bar` kinds. The other kinds take their way from
    /// their name and ignore this. JSON `orientation`, `"columns"` or `"bars"`, left out when
    /// `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orientation: Option<Orientation>,
    /// Flipped: the value axis runs the other way, so columns hang from the top and bars grow
    /// leftward. The whole chart is mirrored along the value axis (labels beyond a column's end
    /// go below it, category labels sit on the baseline's side), except that a stack keeps its
    /// reading order: a column still reads top to bottom and a bar left to right in
    /// [`ChartSpec::segment_order`]. Honoured by the waterfall kinds; the other kinds ignore it.
    /// JSON `flip`, left out when false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub flip: bool,
    /// The waterfall kinds' totals, connector breaks and grounds; the other kinds ignore it.
    /// JSON `waterfall`, left out when it is the default.
    #[serde(default, skip_serializing_if = "Waterfall::is_default")]
    pub waterfall: Waterfall,
    /// A scatter or bubble chart's axes; the other kinds draw none. Default: none drawn;
    /// [`ChartSpec::new`] gives a scatter or bubble chart both ([`Axes::for_kind`]). JSON `axes`,
    /// left out when it is the default.
    #[serde(default, skip_serializing_if = "Axes::is_default")]
    pub axes: Axes,
    /// How a scatter or bubble chart's points are drawn, and how large a line chart's markers are;
    /// the other kinds ignore it. JSON `markers`, left out when it is the default.
    #[serde(default, skip_serializing_if = "Markers::is_default")]
    pub markers: Markers,
    /// Where the data came from, when it is linked. Default: `None`.
    pub link: Option<LinkRecord>,
    /// Element name, used to address the chart (for example by a fill command). Default: `None`.
    pub name: Option<String>,
    /// Unknown JSON keys, kept for the next save. Must not repeat a field name above.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl ChartSpec {
    /// A spec of `kind` over `data`, at the current version, with every other field at its
    /// default, and in a scatter or bubble chart both axes shown.
    pub fn new(kind: Kind, data: DataTable) -> Self {
        Self {
            v: SPEC_VERSION,
            kind,
            data,
            segment_order: SegmentOrder::default(),
            decorations: Vec::new(),
            labels: LabelOptions::for_kind(kind),
            style: StyleRef::default(),
            orientation: None,
            flip: false,
            waterfall: Waterfall::default(),
            axes: Axes::for_kind(kind),
            markers: Markers::default(),
            link: None,
            name: None,
            extra: Map::new(),
        }
    }

    /// The way the chart's bars run: [`ChartSpec::orientation`] for the waterfall kinds and the
    /// line chart, else (and when it is `None`) the kind's own.
    pub fn effective_orientation(&self) -> Orientation {
        let own = if self.kind.is_bar() { Orientation::Bars } else { Orientation::Columns };
        if self.kind.is_waterfall() || self.kind.is_line() { self.orientation.unwrap_or(own) } else { own }
    }

    /// The JSON keys this build did not recognise, as paths: `"totals"`, `"labels.style"`,
    /// `"labels.formatAbs.x"`, `"style.font"`, `"style.cells[0].outline"`, `"style.waterfall.x"`,
    /// `"waterfall.x"`, `"waterfall.totals[0].x"`, `"waterfall.ground[1].x"`, `"axes.y"`,
    /// `"axes.x.minor"`, `"markers.x"`, `"data.note"`, `"data.series[1].unit"`,
    /// `"data.series[1].line.x"`. Empty for a spec this build fully understands: `data.widths`
    /// ([`DataTable::widths`]) and `data.groups` ([`DataTable::groups`]) are not among them.
    ///
    /// The keys are kept and written back on save, but this build cannot honour them, so an app
    /// should ask the user before saving changes over a spec that has any.
    pub fn unknown_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.extra.keys().cloned().collect();
        keys.extend(self.labels.extra.keys().map(|k| format!("labels.{k}")));
        for (name, f) in [("formatAbs", &self.labels.format_abs), ("formatPct", &self.labels.format_pct)] {
            keys.extend(f.extra.keys().map(|k| format!("labels.{name}.{k}")));
        }
        keys.extend(self.style.extra.keys().map(|k| format!("style.{k}")));
        for (i, c) in self.style.cells.iter().enumerate() {
            keys.extend(c.extra.keys().map(|k| format!("style.cells[{i}].{k}")));
        }
        keys.extend(self.style.waterfall.extra.keys().map(|k| format!("style.waterfall.{k}")));
        keys.extend(self.waterfall.extra.keys().map(|k| format!("waterfall.{k}")));
        for (i, t) in self.waterfall.totals.iter().enumerate() {
            keys.extend(t.extra.keys().map(|k| format!("waterfall.totals[{i}].{k}")));
        }
        for (i, g) in self.waterfall.ground.iter().enumerate() {
            keys.extend(g.extra.keys().map(|k| format!("waterfall.ground[{i}].{k}")));
        }
        keys.extend(self.axes.extra.keys().map(|k| format!("axes.{k}")));
        for (name, axis) in [("value", &self.axes.value), ("x", &self.axes.x)] {
            keys.extend(axis.extra.keys().map(|k| format!("axes.{name}.{k}")));
        }
        keys.extend(self.markers.extra.keys().map(|k| format!("markers.{k}")));
        let row = |k: &str| [ExtraRow::Widths, ExtraRow::Groups].iter().any(|r| r.key() == k);
        keys.extend(self.data.extra.keys().filter(|k| !row(k)).map(|k| format!("data.{k}")));
        for (j, s) in self.data.series.iter().enumerate() {
            keys.extend(s.extra.keys().map(|k| format!("data.series[{j}].{k}")));
            keys.extend(s.line.extra.keys().map(|k| format!("data.series[{j}].line.{k}")));
        }
        keys
    }

    /// Replaces the data, keeping each colour override (`style.cells`) with its series and
    /// category when they move, so a recolour survives a data edit or a link update that
    /// rewrites the whole table.
    ///
    /// - An override follows the series of the same name, and the category of the same name
    ///   (for names that repeat, such as blank spacer categories, the n-th of that name).
    /// - A series or category that was renamed in place (a new name at the same index, where
    ///   the old name is gone and the new name is new) keeps its overrides.
    /// - Overrides of a series or category that is no longer there are dropped.
    ///
    /// The waterfall's totals, breaks and grounds ([`ChartSpec::waterfall`]) follow their
    /// series and categories in the same way, and those whose series or category is gone are
    /// dropped. A break follows the category before it.
    ///
    /// A unit Mekko's widths ([`DataTable::widths`]) and the groups of a scatter or bubble chart's
    /// points ([`DataTable::groups`]) follow their categories too, unless the new table brings its
    /// own.
    ///
    /// In a scatter or bubble chart the overrides count the points and their groups, and follow
    /// those: a point's stays on it whichever group it is in now, and a group's goes to the group of
    /// the same name, or to the new name all its points were given.
    ///
    /// Unknown keys are kept too: where the new table, or a new series, has none, it takes the
    /// old table's, or the old series' that it was matched with. So is the look of a series' line
    /// ([`Series::line`]) where the new series has the default.
    pub fn replace_data(&mut self, mut data: DataTable) {
        let names = |t: &DataTable| -> Vec<String> { t.series.iter().map(|s| s.name.clone()).collect() };
        let (old_s, new_s) = (names(&self.data), names(&data));
        let (old_c, new_c) = (&self.data.categories, &data.categories);
        let points = self.kind.is_points();
        self.style.cells.retain_mut(|c| {
            if points {
                return true; // `points_follow` moves these, once the new table is in.
            }
            let Some(series) = moved(&old_s, &new_s, c.series) else {
                return false;
            };
            let category = match c.category {
                Some(i) => match moved(old_c, new_c, i) {
                    Some(i) => Some(i),
                    None => return false,
                },
                None => None,
            };
            c.series = series;
            c.category = category;
            true
        });
        let widths = carried_widths(&self.data, &data);
        let groups = carried_groups(&self.data, &data);
        let was = self.data.point_groups();
        let of_point: Vec<Option<usize>> = (0..old_c.len()).map(|i| moved(old_c, new_c, i)).collect();
        let wf = &mut self.waterfall;
        wf.totals.retain_mut(|t| match (moved(&old_s, &new_s, t.series), moved(old_c, new_c, t.category)) {
            (Some(series), Some(category)) => {
                (t.series, t.category) = (series, category);
                true
            }
            _ => false,
        });
        wf.breaks.retain_mut(|b| match moved(old_c, new_c, *b) {
            Some(i) => {
                *b = i;
                true
            }
            None => false,
        });
        wf.ground.retain_mut(|g| {
            let series = match g.series {
                Some(j) => match moved(&old_s, &new_s, j) {
                    Some(j) => Some(j),
                    None => return false,
                },
                None => None,
            };
            match moved(old_c, new_c, g.category) {
                Some(category) => {
                    (g.series, g.category) = (series, category);
                    true
                }
                None => false,
            }
        });
        if data.extra.is_empty() {
            data.extra = std::mem::take(&mut self.data.extra);
        }
        if let Some(widths) = widths {
            data.set_widths(widths);
        }
        if let Some(groups) = groups {
            data.set_groups(groups);
        }
        for (j, old) in self.data.series.iter_mut().enumerate() {
            let Some(new) = moved(&old_s, &new_s, j).and_then(|k| data.series.get_mut(k)) else {
                continue;
            };
            if new.extra.is_empty() {
                new.extra = std::mem::take(&mut old.extra);
            }
            if new.line.is_default() {
                new.line = std::mem::take(&mut old.line);
            }
        }
        self.data = data;
        if points {
            self.points_follow(&was, &|i| of_point.get(i).copied().flatten());
        }
    }
}

/// The column widths of `old` in the order of `new`'s categories; `None` when `new` brings its own,
/// or `old`'s row can't be read (it is then kept as it is, with the unknown keys).
fn carried_widths(old: &DataTable, new: &DataTable) -> Option<Vec<Option<f64>>> {
    if new.extra.contains_key(ExtraRow::Widths.key()) {
        return None;
    }
    let mut row = vec![None; new.categories.len()];
    for (i, width) in old.widths().ok()?.into_iter().enumerate() {
        if let Some(slot) = moved(&old.categories, &new.categories, i).and_then(|k| row.get_mut(k)) {
            *slot = width;
        }
    }
    Some(row)
}

/// The groups of `old`'s points in the order of `new`'s categories; `None` when `new` brings its own,
/// or `old`'s row can't be read (it is then kept as it is, with the unknown keys).
fn carried_groups(old: &DataTable, new: &DataTable) -> Option<Vec<String>> {
    if new.extra.contains_key(ExtraRow::Groups.key()) {
        return None;
    }
    let mut row = vec![String::new(); new.categories.len()];
    for (i, name) in old.groups().ok()?.into_iter().enumerate() {
        if let Some(slot) = moved(&old.categories, &new.categories, i).and_then(|k| row.get_mut(k)) {
            *slot = name;
        }
    }
    Some(row)
}

/// Where the name at `i` in `old` is in `new`: the same occurrence of the same name, else `i`
/// when that name was renamed in place.
fn moved(old: &[String], new: &[String], i: usize) -> Option<usize> {
    let name = old.get(i)?;
    let nth = old.iter().take(i).filter(|n| *n == name).count();
    if let Some(k) = new.iter().enumerate().filter(|(_, n)| *n == name).nth(nth).map(|(k, _)| k) {
        return Some(k);
    }
    let renamed = new.get(i).is_some_and(|n| !old.contains(n)) && !new.contains(name);
    renamed.then_some(i)
}

/// Chart kinds. This build lays out those up to [`Kind::Line`]; the rest are names it can read and
/// write, and [`crate::layout`] returns [`crate::LayoutError::UnsupportedKind`] for
/// them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum Kind {
    /// Stacked columns.
    StackedColumn,
    /// Stacked horizontal bars.
    StackedBar,
    /// 100% stacked columns.
    PercentColumn,
    /// 100% stacked horizontal bars.
    PercentBar,
    /// Clustered columns.
    ClusteredColumn,
    /// Clustered horizontal bars.
    ClusteredBar,
    /// Waterfall that builds up: the running level starts at 0 on the left, so steps add up from
    /// left to right. See [`crate::Waterfall`].
    WaterfallBuildUp,
    /// Waterfall that builds down: the running level starts at 0 on the right, so a first
    /// computed cell is the total of the steps after it, and positive steps hang down from it.
    /// See [`crate::Waterfall`].
    WaterfallBuildDown,
    /// Mekko with a % axis: stacked columns that touch and fill the plot, each 100% tall and as
    /// wide as its share of all the columns' totals, so a segment's area is proportional to its
    /// value. Negative values are an error.
    MekkoPercent,
    /// Mekko with a unit axis: stacked columns that touch and fill the plot, as tall as their
    /// values and as wide as their entries in the widths row ([`DataTable::widths`]), which has
    /// nothing to do with the heights. Negative values are an error.
    MekkoUnit,
    /// Scatter: a marker at each point's X and Y values. The table's categories are the points, its
    /// first series is X and its second Y ([`crate::Markers`] and [`Axes`] say how it is drawn). It
    /// is labelled with its points' names when [`LabelOptions::segments`] is on.
    Scatter,
    /// Bubble: a scatter chart whose markers are circles as large as the third series says.
    Bubble,
    /// Line: each series a line through its values, with a point in the middle of each category's
    /// slot. With [`ChartSpec::orientation`] at [`Orientation::Bars`] the lines run down the page.
    /// [`Series::line`] says how each one is drawn.
    Line,
    /// Stacked area (not laid out yet).
    StackedArea,
    /// 100% area (not laid out yet).
    PercentArea,
    /// Combination (not laid out yet).
    Combination,
    /// Pie (not laid out yet).
    Pie,
    /// Doughnut (not laid out yet).
    Doughnut,
    /// Gantt (not laid out yet).
    Gantt,
}

impl Kind {
    /// Every kind, in declaration order.
    pub const ALL: [Kind; 19] = [
        Kind::StackedColumn,
        Kind::StackedBar,
        Kind::PercentColumn,
        Kind::PercentBar,
        Kind::ClusteredColumn,
        Kind::ClusteredBar,
        Kind::WaterfallBuildUp,
        Kind::WaterfallBuildDown,
        Kind::MekkoPercent,
        Kind::MekkoUnit,
        Kind::Scatter,
        Kind::Bubble,
        Kind::Line,
        Kind::StackedArea,
        Kind::PercentArea,
        Kind::Combination,
        Kind::Pie,
        Kind::Doughnut,
        Kind::Gantt,
    ];

    /// True when this build's [`crate::layout`] can lay out this kind.
    pub const fn is_supported(self) -> bool {
        matches!(
            self,
            Kind::StackedColumn
                | Kind::StackedBar
                | Kind::PercentColumn
                | Kind::PercentBar
                | Kind::ClusteredColumn
                | Kind::ClusteredBar
                | Kind::WaterfallBuildUp
                | Kind::WaterfallBuildDown
                | Kind::MekkoPercent
                | Kind::MekkoUnit
                | Kind::Scatter
                | Kind::Bubble
                | Kind::Line
        )
    }

    /// True for the line chart, whose series are lines through their values rather than columns.
    pub const fn is_line(self) -> bool {
        matches!(self, Kind::Line)
    }

    /// True for the two kinds that draw a point for each category, at the values of the first series
    /// across and the second up.
    pub const fn is_points(self) -> bool {
        matches!(self, Kind::Scatter | Kind::Bubble)
    }

    /// The series the kind can't be drawn without: X and Y in a scatter chart, and the size in a
    /// bubble chart; 0 for the other kinds.
    pub const fn needs_series(self) -> usize {
        match self {
            Kind::Scatter => 2,
            Kind::Bubble => 3,
            _ => 0,
        }
    }

    /// True for the two Mekko kinds, whose columns' widths carry a value.
    pub const fn is_mekko(self) -> bool {
        matches!(self, Kind::MekkoPercent | Kind::MekkoUnit)
    }

    /// True for the two waterfall kinds.
    pub const fn is_waterfall(self) -> bool {
        matches!(self, Kind::WaterfallBuildUp | Kind::WaterfallBuildDown)
    }

    /// True for the kinds named as bars (`StackedBar`, `PercentBar`, `ClusteredBar`). A
    /// waterfall or a line chart runs as bars when [`ChartSpec::orientation`] says so; see
    /// [`ChartSpec::effective_orientation`].
    pub const fn is_bar(self) -> bool {
        matches!(self, Kind::StackedBar | Kind::PercentBar | Kind::ClusteredBar)
    }

    /// True for the kinds whose value axis is a share of 100%.
    pub const fn is_percent(self) -> bool {
        matches!(self, Kind::PercentColumn | Kind::PercentBar | Kind::PercentArea | Kind::MekkoPercent)
    }
}

/// A categories × series table. Every series has one value per category.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DataTable {
    /// Category names, in display order; no two may be the same, except blank ones (empty or
    /// only whitespace), which may repeat as spacers, and the points of a scatter or bubble chart. A name may hold line breaks (`\n`, or
    /// `\r\n`); its label is drawn on several lines.
    pub categories: Vec<String>,
    /// The series, in sheet order: the first is the sheet's first series row. By default
    /// ([`SegmentOrder::Sheet`]) series 0 is drawn at the top of a column's stack and at the left
    /// of a bar's, as it is listed first.
    pub series: Vec<Series>,
    /// Unknown JSON keys, kept for the next save. Must not repeat a field name above.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl DataTable {
    /// A table of `categories` × `series`, with no unknown keys.
    pub fn new(categories: Vec<String>, series: Vec<Series>) -> Self {
        Self { categories, series, extra: Map::new() }
    }

    /// A unit Mekko's column widths, one per category, in whatever unit they are typed in: only
    /// their proportions show. The other kinds ignore them. They are kept in `extra` under `widths`
    /// (JSON `data.widths`: a list of numbers and `null`s), where a linked block read with that row
    /// puts them ([`ExtraRow::Widths`]). A missing row is all `None`, a shorter one is padded with
    /// `None`, and entries past the last category are ignored.
    ///
    /// A category with no width (`None` or 0) has a column of no width, whose segments aren't
    /// drawn ([`crate::Warning::NoColumnWidth`]); when no category has one, the columns are drawn
    /// equally wide ([`crate::Warning::NoColumnWidths`]).
    ///
    /// # Errors
    ///
    /// [`crate::LayoutError::BadColumnWidth`] when the row is not a list, or an entry is neither
    /// `null` nor a finite number that isn't negative.
    pub fn widths(&self) -> Result<Vec<Option<f64>>, crate::LayoutError> {
        let mut out = vec![None; self.categories.len()];
        let entries = match self.extra.get(ExtraRow::Widths.key()) {
            None => return Ok(out),
            Some(Value::Array(entries)) => entries,
            Some(_) => return Err(crate::LayoutError::BadColumnWidth { category: 0 }),
        };
        for (category, (slot, v)) in out.iter_mut().zip(entries).enumerate() {
            if !v.is_null() {
                let width = v.as_f64().filter(|w| w.is_finite() && *w >= 0.0);
                *slot = Some(width.ok_or(crate::LayoutError::BadColumnWidth { category })?);
            }
        }
        Ok(out)
    }

    /// Sets a unit Mekko's column widths (see [`DataTable::widths`]); a list with no entry removes
    /// the row. An entry that is not finite is written as `null`.
    pub fn set_widths(&mut self, widths: Vec<Option<f64>>) {
        let key = ExtraRow::Widths.key();
        if widths.iter().any(Option::is_some) {
            self.extra.insert(key.into(), widths.into_iter().map(Value::from).collect());
        } else {
            self.extra.remove(key);
        }
    }
}

/// One data series.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Series {
    /// Series name; no two series in a table may share one. It may hold line breaks, like a
    /// category name.
    pub name: String,
    /// One value per category; `None` (JSON `null`) is an empty cell, drawn as 0 with no label. A
    /// line chart draws its line past it, unless [`LineStyle::missing`] says otherwise.
    pub values: Vec<Option<f64>>,
    /// How the series is drawn in a line chart; the other kinds ignore it. JSON `line`, left out
    /// when it is the default.
    #[serde(default, skip_serializing_if = "LineStyle::is_default")]
    pub line: LineStyle,
    /// Unknown JSON keys, kept for the next save. Must not repeat a field name above.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Series {
    /// A series called `name`, with the usual line and no unknown keys.
    pub fn new(name: impl Into<String>, values: Vec<Option<f64>>) -> Self {
        Self { name: name.into(), values, line: LineStyle::default(), extra: Map::new() }
    }
}

/// Which way a chart's bars run. JSON `"columns"` or `"bars"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Orientation {
    /// Categories left to right, values bottom to top.
    Columns,
    /// Categories top to bottom, values left to right.
    Bars,
}

/// The order of the segments in the stacked, 100% and waterfall kinds. Positive values stack up
/// from zero (in a waterfall, from the running level) and negative values down from it, whatever
/// the order; the order says which series comes where along the stack.
///
/// Bars are columns turned a quarter turn clockwise, so the top of a column is the right-hand
/// end of a bar. The clustered kinds ignore the order: series 0 is the leftmost column of each
/// cluster, and the top bar of each cluster of bars.
///
/// Series labels follow it: a legend lists the series as the stacks show them (top to bottom
/// for columns, left to right for bars), and labels beside the first category sit on their own
/// segments.
///
/// JSON: `"sheet"` or `"reverse"`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum SegmentOrder {
    /// Sheet order: a column reads from top to bottom in series order, as the sheet does, so
    /// series 0 is at the top. Its positive segments are stacked from the last series up, and
    /// its negative segments from the first series down, so a column of both signs reads in
    /// series order too: the positive series above the zero line, then the negative ones below
    /// it. A bar reads left to right in series order: the
    /// negative series left of the zero line, then the positive ones right of it, so the first
    /// positive series is on zero and the first negative one at the bar's left-hand end.
    #[default]
    Sheet,
    /// The mirror image of [`SegmentOrder::Sheet`]: a column reads from bottom to top in series
    /// order (the negative series below the zero line, then the positive ones above it), so
    /// series 0 is at the bottom. Positive segments are stacked from the first series up, and
    /// negative segments from the last series down. A bar reads right to left in series order,
    /// so its last positive series is on zero.
    Reverse,
}

impl SegmentOrder {
    /// Whether this is the default, [`SegmentOrder::Sheet`] (so it needn't be written).
    pub fn is_default(&self) -> bool {
        *self == SegmentOrder::default()
    }
}

/// Extra elements on a chart.
///
/// This build draws only [`Decoration::TotalLabels`]. [`crate::layout`] ignores the others, so a
/// spec that carries them still lays out; an app that offers one has to say it isn't drawn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type")]
#[non_exhaustive]
pub enum Decoration {
    /// A total label beyond the end of each column or bar: the signed sum of the category's cells
    /// (`None` as 0), so `12.5, 6, -3` totals `15.5` and `-1, -2.5` totals `-3.5`. The label sits
    /// 4 pt beyond the end on the total's own side of zero: a total of 0 or more beyond the
    /// positive end (the zero line when there is no positive part), a negative one beyond the
    /// negative end, even when the column has a positive part too.
    ///
    /// On a waterfall each column gets one beyond its end: a step column its net step (beyond
    /// its top when it rises, its bottom when it falls), a total column its total (beyond its
    /// far end from 0), signed. A total alone in its column has that label anyway. A line chart
    /// draws none.
    TotalLabels,
    /// Connectors between waterfall columns at the running level; see [`crate::Waterfall`]. The
    /// other kinds ignore it.
    Connectors,
    /// An arrow showing the difference between two categories (not drawn yet).
    DifferenceArrow {
        /// Category index the arrow starts at.
        from: usize,
        /// Category index the arrow ends at.
        to: usize,
    },
    /// A compound annual growth rate label between two categories (not drawn yet).
    CagrLabel {
        /// First category index.
        from: usize,
        /// Last category index.
        to: usize,
    },
}

/// How values are labelled.
///
/// Defaults: `segments = true` (`false` for a line chart), `decimals = 0`, `hide_zero = true`,
/// `percent = true` for the 100% kinds, else `false`, `sum_to_total = false`, and the default
/// number formats. [`Default`] cannot see the kind, so it gives `segments = true` and
/// `percent = false`; [`LabelOptions::for_kind`] and [`ChartSpec`]'s deserialiser apply the kind's
/// defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LabelOptions {
    /// Label each segment with its value. When false and there is more than one series, the series
    /// names are drawn instead. In a scatter or bubble chart, label each point with its name; in a
    /// line chart, each point with its value, and the series names are drawn either way.
    pub segments: bool,
    /// Decimal places in labels, `0..=6`: a shorthand for both number formats, used where a
    /// format leaves its own `decimals` unset.
    pub decimals: u8,
    /// Label each segment with its share of its category's total (the signed sum of the
    /// category's values), in percent, instead of its raw value. Each share is rounded on its own
    /// to the share format's decimals, as a cell showing it would be, so three equal thirds show
    /// 33%, 33% and 33%; [`LabelOptions::sum_to_total`] rounds them so they add up to 100.
    ///
    /// Applies to every kind laid out except the waterfalls, which ignore it and label values
    /// (see [`crate::Waterfall`]); it is the default only for the 100% kinds. In stacked and
    /// clustered charts, a category whose total is 0 gets no segment labels, and a category that
    /// mixes positive and negative values can have shares below 0 or above 100, which are
    /// labelled like any other.
    pub percent: bool,
    /// Round each category's shares together with [`crate::round_preserving_total`], so that
    /// they add up to 100 as shown: three equal thirds show 33%, 33% and 34%. Default: false,
    /// each share rounded on its own. A category whose shares are too large to round together
    /// (possible only when it mixes signs, so its total is small next to its values) has each
    /// rounded on its own instead. JSON `sumToTotal`, left out when false.
    #[serde(skip_serializing_if = "is_false")]
    pub sum_to_total: bool,
    /// Omit labels for values that are exactly zero.
    pub hide_zero: bool,
    /// Where series labels go when they are drawn (segment labels off, more than one series).
    /// Default: [`SeriesLabelPlacement::Legend`]. A line chart ignores it: each name is beside its
    /// line's last point.
    pub series_labels: SeriesLabelPlacement,
    /// The number format of values: segment values and total labels. Default:
    /// [`NumberFormat::default`], which groups thousands and takes `decimals` from above. JSON
    /// `formatAbs`, left out when it is the default.
    #[serde(skip_serializing_if = "is_default_abs")]
    pub format_abs: NumberFormat,
    /// The number format of shares (`percent` labels). Default: [`NumberFormat::percent`], the
    /// same with the suffix `%`; a `formatPct` read with fields missing takes them from it. Its
    /// `magnitude` must be 0. JSON `formatPct`, left out when it is the default.
    #[serde(deserialize_with = "de_pct", skip_serializing_if = "is_default_pct")]
    pub format_pct: NumberFormat,
    /// Unknown JSON keys, kept for the next save. Must not repeat a field name above.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn is_default_abs(f: &NumberFormat) -> bool {
    *f == NumberFormat::default()
}

fn is_default_pct(f: &NumberFormat) -> bool {
    *f == NumberFormat::percent()
}

impl Default for LabelOptions {
    fn default() -> Self {
        Self {
            segments: true,
            decimals: 0,
            percent: false,
            sum_to_total: false,
            hide_zero: true,
            series_labels: SeriesLabelPlacement::Legend,
            format_abs: NumberFormat::default(),
            format_pct: NumberFormat::percent(),
            extra: Map::new(),
        }
    }
}

impl LabelOptions {
    /// The defaults for `kind`: as [`Default`], with `percent` true for the 100% kinds, and the
    /// points of a line chart not labelled.
    pub fn for_kind(kind: Kind) -> Self {
        Self { segments: !kind.is_line(), percent: kind.is_percent(), ..Self::default() }
    }

    /// The format [`crate::layout`] passes to the [`crate::NumberFormatter`]: `format_pct` for
    /// shares (`share` true), else `format_abs`, with `decimals` filled in from
    /// [`LabelOptions::decimals`] when the format leaves it unset.
    pub fn number_format(&self, share: bool) -> NumberFormat {
        let f = if share { &self.format_pct } else { &self.format_abs };
        NumberFormat { decimals: Some(f.decimals.unwrap_or(self.decimals)), ..f.clone() }
    }
}

/// Where series labels go, in every kind but the line chart. They sit in a band left of the plot
/// for columns, above it for bars.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum SeriesLabelPlacement {
    /// A legend: the band is split evenly, one slot per series. Stacks list the series as
    /// [`ChartSpec::segment_order`] reads them: in sheet order, series 0 in the top slot for
    /// columns and the leftmost slot for bars; reversed, in the bottom slot and the rightmost
    /// one. Clusters list series 0 at the top for columns and at the left for bars, whatever the
    /// order. A label longer than its slot is drawn all the same, and marked crowded
    /// ([`crate::DisplayList::crowded`]).
    #[default]
    Legend,
    /// Beside the first category: each label is centred on its series' segment in the first
    /// column (vertically) or the first bar (horizontally). Overlapping labels are pushed apart
    /// as little as possible, keeping their order and staying within the band. A series with no
    /// visible segment in the first category (zero or `None`) gets no label. If the labels cannot
    /// all fit along the band, they are spaced evenly along it, overlapping alike, and marked
    /// crowded ([`crate::DisplayList::crowded`]).
    Beside,
}

/// Theme colour slots by series index, and the label size.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StyleRef {
    /// Accent slot (1..=6) for each series by index. Empty, or an entry outside 1..=6, means the
    /// default: accent1..accent6 cycling by series index.
    pub series_slots: Vec<u8>,
    /// The size, in points, every label is drawn at; `None` (the default) means the app's
    /// default size. The crate does not measure text, so the app applies it in its
    /// [`crate::TextMeasurer`] and renderer; [`crate::layout`] only checks it is finite and in
    /// [`crate::MIN_LABEL_SIZE`]`..=`[`crate::MAX_LABEL_SIZE`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_size: Option<f64>,
    /// Colours set by hand on one series or one segment, which win over `series_slots` and are
    /// kept across redraws. See [`CellStyle`] for which wins; [`StyleRef::set_fill`] edits them.
    /// JSON `cells`, left out when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cells: Vec<CellStyle>,
    /// A waterfall's colours for rises, falls and totals; see [`WaterfallColors`]. JSON
    /// `waterfall`, left out when nothing is set.
    #[serde(skip_serializing_if = "WaterfallColors::is_default")]
    pub waterfall: WaterfallColors,
    /// Unknown JSON keys, kept for the next save. Must not repeat a field name above.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A style set by hand on one series (`category` is `None`) or on one segment, the cell of
/// `series` in `category`. Indices are into [`ChartSpec::data`], except that a scatter or bubble
/// chart's `series` is a group of its points ([`ChartSpec::styled_names`]); an entry whose series or
/// category is not there is kept but has no effect ([`ChartSpec::replace_data`] moves entries
/// with their names).
///
/// A segment is filled with the `fill` of the last entry for its own cell that has one, else of
/// the last entry for its series that has one, else with its series' accent
/// ([`StyleRef::accent`]).
///
/// JSON: `{"series": 1, "category": 2, "fill": {"type": "rgb", "hex": "#C00000"}}`; `category`
/// and `fill` are left out when `None`, and unknown keys are kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CellStyle {
    /// The series.
    pub series: usize,
    /// The category, for one segment; `None` for every segment of the series.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<usize>,
    /// The fill colour; `None` leaves the fill as it would be without this entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<ColorSpec>,
    /// Unknown JSON keys, kept for the next save. Must not repeat a field name above.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl CellStyle {
    /// An entry for `series` (and `category`, for one segment) filled with `fill`.
    pub fn new(series: usize, category: Option<usize>, fill: ColorSpec) -> Self {
        Self { series, category, fill: Some(fill), extra: Map::new() }
    }
}

impl StyleRef {
    /// The accent slot, 1..=6, for series `series`.
    pub fn accent(&self, series: usize) -> u8 {
        match self.series_slots.get(series) {
            Some(&slot) if (1..=6).contains(&slot) => slot,
            // `series % 6` is below 6, so the cast cannot truncate.
            _ => (series % 6) as u8 + 1,
        }
    }

    /// What fills the segment of `series` in `category`: [`Backdrop::Custom`] with the index of
    /// the [`CellStyle`] whose `fill` applies, else [`Backdrop::Series`]. This is the paint
    /// [`crate::layout`] gives the segment's rectangle.
    pub fn segment_fill(&self, series: usize, category: usize) -> Backdrop {
        let last = |cat: Option<usize>| self.cells.iter().rposition(|c| c.series == series && c.category == cat && c.fill.is_some());
        last(Some(category)).or_else(|| last(None)).map_or(Backdrop::Series(series), Backdrop::Custom)
    }

    /// The colour of a data fill: series `n`'s accent, or a [`CellStyle`]'s fill. A `Custom`
    /// index past `cells` names a waterfall colour ([`StyleRef::step_fill`]): `cells.len()` up,
    /// `+ 1` down, `+ 2` total. `None` for a `Custom` index with no entry or no fill.
    pub fn fill_color(&self, fill: Backdrop) -> Option<ColorSpec> {
        match fill {
            Backdrop::Series(j) => Some(ColorSpec::accent(self.accent(j))),
            Backdrop::Custom(k) => match self.cells.get(k) {
                Some(c) => c.fill.clone(),
                None => {
                    let role =
                        [StepRole::Up, StepRole::Down, StepRole::Total].into_iter().find(|r| Some(k) == self.cells.len().checked_add(r.offset()))?;
                    self.waterfall.get(role).cloned()
                }
            },
        }
    }

    /// What fills a waterfall's segment of `series` in `category`, showing `role`: a colour set
    /// by hand on that cell wins; then the waterfall's colour for the role
    /// ([`StyleRef::waterfall`]), as [`Backdrop::Custom`] with the index `cells.len()` (up),
    /// `+ 1` (down) or `+ 2` (total); then as [`StyleRef::segment_fill`]. This is the paint
    /// [`crate::layout`] gives a waterfall segment's rectangle.
    pub fn step_fill(&self, series: usize, category: usize, role: StepRole) -> Backdrop {
        let own = self.cells.iter().rposition(|c| c.series == series && c.category == Some(category) && c.fill.is_some());
        match own {
            Some(k) => Backdrop::Custom(k),
            None if self.waterfall.get(role).is_some() => Backdrop::Custom(self.cells.len().saturating_add(role.offset())),
            None => self.segment_fill(series, category),
        }
    }

    /// Sets the fill of one series (`category` `None`) or one segment, or clears it with
    /// `None`. The last entry for exactly that series and category is updated (or a new one
    /// added); earlier duplicates lose their fill, and entries left with nothing in them are
    /// removed. Overrides of other cells are untouched: clearing a series' fill leaves the fills
    /// of its single segments.
    pub fn set_fill(&mut self, series: usize, category: Option<usize>, fill: Option<ColorSpec>) {
        let same = |c: &CellStyle| c.series == series && c.category == category;
        let last = self.cells.iter().rposition(same);
        for (k, c) in self.cells.iter_mut().enumerate() {
            if same(c) {
                c.fill = if Some(k) == last { fill.clone() } else { None };
            }
        }
        self.cells.retain(|c| !same(c) || c.fill.is_some() || !c.extra.is_empty());
        if last.is_none()
            && let Some(fill) = fill
        {
            self.cells.push(CellStyle::new(series, category, fill));
        }
    }
}

/// Where a linked chart's data comes from, and when it was last read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkRecord {
    /// The source.
    pub source: LinkSource,
    /// Hex SHA-256 of the canonical JSON of `data` (computed by the apps).
    pub values_hash: String,
    /// When the data was last read, RFC 3339.
    pub updated: String,
    /// Update automatically when the source changes. Default: false.
    #[serde(default)]
    pub auto: bool,
    /// A stable id for the link: 32 lowercase hex digits. The workbook keeps a hidden defined name
    /// made from it ([`LinkRecord::defined_name`]), so the link follows its block when rows are
    /// inserted above it or the block moves; the source's range or name is the fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_id: Option<String>,
}

impl LinkRecord {
    /// The hidden defined name a workbook keeps for this link's block: `_craft_link_` and the id.
    pub fn defined_name(&self) -> Option<String> {
        self.link_id.as_deref().filter(|id| is_link_id(id)).map(|id| format!("{LINK_NAME_PREFIX}{id}"))
    }
}

/// The start of the hidden defined name a workbook keeps for a link.
pub const LINK_NAME_PREFIX: &str = "_craft_link_";

/// Whether `id` is a link id: 32 lowercase hex digits.
pub fn is_link_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// How a block is read as chart data. The default is the plain reading: category names across
/// the first row, series names down the first column, values in the rest.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BlockLayout {
    /// Where series names are: the first column (default), or nowhere (series are named
    /// `Series 1`, `Series 2`, …).
    pub series_names: SeriesNames,
    /// Where category names are: the first row (default), or nowhere (categories are unnamed).
    pub category_names: CategoryNames,
    /// Rows of the block, right after the category row, that hold other figures than series:
    /// read in this order into the table's `refTotal`, `widths` and `groups` (see [`ExtraRow`]).
    pub extra_rows: Vec<ExtraRow>,
    /// Read hidden rows and columns too. Default: they are skipped.
    pub include_hidden: bool,
}

impl BlockLayout {
    /// Whether this is the plain reading (so it needn't be written).
    pub fn is_default(&self) -> bool {
        *self == BlockLayout::default()
    }
}

/// Where a block's series names are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SeriesNames {
    /// Down the block's first column.
    #[default]
    FirstColumn,
    /// Nowhere: series are named `Series 1`, `Series 2`, ….
    None,
}

/// Where a block's category names are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CategoryNames {
    /// Across the block's first row.
    #[default]
    FirstRow,
    /// Nowhere: categories are unnamed (blank).
    None,
}

/// A row that isn't a series: the reference total a 100% chart's column stands for (`refTotal`), a
/// unit Mekko's column widths (`widths`), or the groups of a scatter or bubble chart's points
/// (`groups`). Read into `DataTable.extra` under that key, one number (for groups, one text) or
/// `null` per category.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum ExtraRow {
    /// What each category's total stands for in a 100% chart (`100% =`).
    RefTotal,
    /// A unit Mekko's column widths.
    Widths,
    /// The group each point of a scatter or bubble chart is in: a row of text.
    Groups,
}

impl ExtraRow {
    /// Its key in `DataTable.extra`.
    pub fn key(self) -> &'static str {
        match self {
            ExtraRow::RefTotal => "refTotal",
            ExtraRow::Widths => "widths",
            ExtraRow::Groups => "groups",
        }
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// A link source. Only one of `range` and `name` is set. `transposed` and `layout` say how the
/// block is read; they are left out of the JSON when they are the plain reading.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "type")]
#[non_exhaustive]
pub enum LinkSource {
    /// A workbook file.
    Workbook {
        /// Absolute, or relative to the deck's folder.
        path: String,
        /// Sheet name.
        sheet: String,
        /// A1-notation range.
        range: Option<String>,
        /// Workbook defined name.
        name: Option<String>,
        /// Rows and columns swap before the block is read (categories down the first column,
        /// series across the first row).
        #[serde(default, skip_serializing_if = "is_false")]
        transposed: bool,
        /// How the block is read.
        #[serde(default, skip_serializing_if = "BlockLayout::is_default")]
        layout: BlockLayout,
    },
    /// A workbook held by the embedding host.
    Dataroom {
        /// The host's file id.
        file_id: String,
        /// Sheet name.
        sheet: String,
        /// A1-notation range.
        range: Option<String>,
        /// Workbook defined name.
        name: Option<String>,
        /// Rows and columns swap before the block is read (categories down the first column,
        /// series across the first row).
        #[serde(default, skip_serializing_if = "is_false")]
        transposed: bool,
        /// How the block is read.
        #[serde(default, skip_serializing_if = "BlockLayout::is_default")]
        layout: BlockLayout,
    },
}

impl LinkSource {
    /// The sheet, range and name, whichever kind of source.
    pub fn block(&self) -> (&str, Option<&str>, Option<&str>) {
        match self {
            LinkSource::Workbook { sheet, range, name, .. } | LinkSource::Dataroom { sheet, range, name, .. } => {
                (sheet, range.as_deref(), name.as_deref())
            }
        }
    }
    /// How the block is read: whether it is transposed, and its layout.
    pub fn reading(&self) -> (bool, &BlockLayout) {
        match self {
            LinkSource::Workbook { transposed, layout, .. } | LinkSource::Dataroom { transposed, layout, .. } => (*transposed, layout),
        }
    }
}

/// The JSON shape of [`ChartSpec`], before the version check and kind-dependent defaults.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChartSpecWire {
    v: u32,
    kind: Kind,
    data: DataTable,
    #[serde(default)]
    segment_order: SegmentOrder,
    #[serde(default)]
    decorations: Vec<Decoration>,
    #[serde(default)]
    labels: LabelOptionsWire,
    #[serde(default)]
    style: StyleRef,
    #[serde(default)]
    orientation: Option<Orientation>,
    #[serde(default)]
    flip: bool,
    #[serde(default)]
    waterfall: Waterfall,
    #[serde(default)]
    axes: Axes,
    #[serde(default)]
    markers: Markers,
    #[serde(default)]
    link: Option<LinkRecord>,
    #[serde(default)]
    name: Option<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

/// [`LabelOptions`] as read, so a missing field can take a kind-dependent default.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct LabelOptionsWire {
    segments: Option<bool>,
    decimals: Option<u8>,
    percent: Option<bool>,
    sum_to_total: Option<bool>,
    hide_zero: Option<bool>,
    series_labels: Option<SeriesLabelPlacement>,
    format_abs: Option<NumberFormatWire>,
    format_pct: Option<NumberFormatWire>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

/// Why a spec's JSON was rejected after parsing.
#[derive(Debug)]
struct VersionError(u32);

impl fmt::Display for VersionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unsupported ChartSpec version {}: this build reads version {SPEC_VERSION}", self.0)
    }
}

impl TryFrom<ChartSpecWire> for ChartSpec {
    type Error = VersionError;

    fn try_from(w: ChartSpecWire) -> Result<Self, Self::Error> {
        if w.v != SPEC_VERSION {
            return Err(VersionError(w.v));
        }
        let d = LabelOptions::for_kind(w.kind);
        let labels = LabelOptions {
            segments: w.labels.segments.unwrap_or(d.segments),
            decimals: w.labels.decimals.unwrap_or(d.decimals),
            percent: w.labels.percent.unwrap_or(d.percent),
            sum_to_total: w.labels.sum_to_total.unwrap_or(d.sum_to_total),
            hide_zero: w.labels.hide_zero.unwrap_or(d.hide_zero),
            series_labels: w.labels.series_labels.unwrap_or(d.series_labels),
            format_abs: w.labels.format_abs.map_or(d.format_abs.clone(), |f| f.over(d.format_abs)),
            format_pct: w.labels.format_pct.map_or(d.format_pct.clone(), |f| f.over(d.format_pct)),
            extra: w.labels.extra,
        };
        Ok(Self {
            v: w.v,
            kind: w.kind,
            data: w.data,
            segment_order: w.segment_order,
            decorations: w.decorations,
            labels,
            style: w.style,
            orientation: w.orientation,
            flip: w.flip,
            waterfall: w.waterfall,
            axes: w.axes,
            markers: w.markers,
            link: w.link,
            name: w.name,
            extra: w.extra,
        })
    }
}
