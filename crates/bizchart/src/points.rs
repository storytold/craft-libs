//! Scatter and bubble charts: how the table is read as points, the groups that share a marker, and
//! the options of the markers. The layout side is in `layout/scatter.rs`.
//!
//! The table is the one every kind has. Each category is a point and its name is the point's; the
//! first series holds the X values, the second the Y values, and a bubble chart's third the sizes.
//! A row of text beside them ([`DataTable::groups`]) says which group each point is in. So a
//! datasheet or a linked block needs nothing of its own for points, and a chart that changes kind
//! keeps its data.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::spec::{ChartSpec, DataTable, ExtraRow, Kind};
use crate::{LayoutError, Seg};

/// The most point labels a scatter, bubble or line chart draws: with more than this none is
/// labelled ([`crate::Warning::TooManyPointLabels`]).
pub const MAX_POINT_LABELS: usize = 300;
/// The largest marker ([`Markers::size`]), in points.
pub const MAX_MARKER_PT: f64 = 72.0;
/// The largest [`Markers::largest`]: the biggest bubble is then half as wide as the frame's
/// shorter side.
pub const MAX_BUBBLE_SHARE: f64 = 0.5;

/// Cubic control points this far along a circle's tangents, as a share of its radius, draw it to
/// within 0.03 %.
const ARC: f64 = 0.552_284_749_830_793_6;

/// How the points of a scatter or bubble chart are drawn, and how large the markers of a line
/// chart's points are. The other kinds ignore it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Markers {
    /// A scatter or line chart's marker size, in points: a circle's diameter; the other shapes are
    /// scaled to cover the same area ([`MarkerShape::side`]). 0 draws no markers, and centres each
    /// label of a scatter chart on its point. In `0..=`[`MAX_MARKER_PT`]. Default: 7.
    pub size: f64,
    /// The largest bubble's diameter, as a share of the frame's shorter side. Above 0 and at
    /// most [`MAX_BUBBLE_SHARE`]. Default: 0.2.
    pub largest: f64,
    /// What of a bubble is in proportion to its value. JSON `sizeBy`, left out when it is the
    /// default.
    #[serde(skip_serializing_if = "SizeBy::is_default")]
    pub size_by: SizeBy,
    /// Unknown JSON keys, kept for the next save. Must not repeat a field name above.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for Markers {
    fn default() -> Self {
        Self { size: 7.0, largest: 0.2, size_by: SizeBy::Area, extra: Map::new() }
    }
}

impl Markers {
    /// True when every field is at its default.
    pub fn is_default(&self) -> bool {
        *self == Markers::default()
    }

    /// Whether the sizes are in range.
    pub(crate) fn is_valid(&self) -> bool {
        // `contains` is false for NaN and the infinities too.
        (0.0..=MAX_MARKER_PT).contains(&self.size) && self.largest > 0.0 && self.largest <= MAX_BUBBLE_SHARE
    }

    /// The diameter of the bubble for `value` when the largest value is `most` and its bubble is
    /// `widest` across.
    pub(crate) fn bubble(&self, value: f64, most: f64, widest: f64) -> f64 {
        let share = if most > 0.0 { value / most } else { 0.0 };
        widest
            * match self.size_by {
                SizeBy::Area => share.sqrt(),
                SizeBy::Diameter => share,
            }
    }
}

/// What of a bubble is in proportion to its value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SizeBy {
    /// Its area, as the eye compares them: twice the value has twice the area.
    #[default]
    Area,
    /// Its diameter: twice the value is twice as wide, and has four times the area.
    Diameter,
}

impl SizeBy {
    /// True for [`SizeBy::Area`].
    pub fn is_default(&self) -> bool {
        *self == SizeBy::Area
    }
}

/// The shape of a point's marker. A scatter chart's groups take them in this order, over and
/// over; a bubble is always a circle; a line chart's series have the one they are given
/// ([`crate::LineStyle::marker`], JSON `"circle"`, `"square"`, `"diamond"` or `"triangle"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MarkerShape {
    /// A circle.
    Circle,
    /// A square on its side.
    Square,
    /// A square on its corner.
    Diamond,
    /// A triangle, point up.
    Triangle,
}

impl MarkerShape {
    /// Every shape, in the order the groups take them.
    pub const ALL: [MarkerShape; 4] = [MarkerShape::Circle, MarkerShape::Square, MarkerShape::Diamond, MarkerShape::Triangle];

    /// The shape of the `group`-th group's markers in a chart of `kind`.
    pub(crate) fn of(kind: Kind, group: usize) -> Self {
        if kind == Kind::Bubble {
            return MarkerShape::Circle;
        }
        Self::ALL.get(group % Self::ALL.len()).copied().unwrap_or(MarkerShape::Circle)
    }

    /// The side of the square the shape is drawn in, for it to cover as much as a circle
    /// `diameter` across.
    pub fn side(self, diameter: f64) -> f64 {
        // A circle covers π/4 of its square, a square all of it, the other two half.
        let quarter = std::f64::consts::FRAC_PI_4;
        diameter
            * match self {
                MarkerShape::Circle => 1.0,
                MarkerShape::Square => quarter.sqrt(),
                MarkerShape::Diamond | MarkerShape::Triangle => (2.0 * quarter).sqrt(),
            }
    }

    /// The shape's outline in a square of `side` centred on `(x, y)`, closed: for an app with no
    /// such shape of its own.
    pub fn path(self, x: f64, y: f64, side: f64) -> Vec<Seg> {
        let r = side / 2.0;
        let (left, right, top, bottom) = (x - r, x + r, y - r, y + r);
        let corners: &[(f64, f64)] = match self {
            MarkerShape::Circle => {
                let k = r * ARC;
                return vec![
                    Seg::MoveTo(right, y),
                    Seg::CubicTo(right, y + k, x + k, bottom, x, bottom),
                    Seg::CubicTo(x - k, bottom, left, y + k, left, y),
                    Seg::CubicTo(left, y - k, x - k, top, x, top),
                    Seg::CubicTo(x + k, top, right, y - k, right, y),
                    Seg::Close,
                ];
            }
            MarkerShape::Square => &[(left, top), (right, top), (right, bottom), (left, bottom)],
            MarkerShape::Diamond => &[(x, top), (right, y), (x, bottom), (left, y)],
            MarkerShape::Triangle => &[(x, top), (right, bottom), (left, bottom)],
        };
        let mut d: Vec<Seg> =
            corners.iter().enumerate().map(|(k, &(px, py))| if k == 0 { Seg::MoveTo(px, py) } else { Seg::LineTo(px, py) }).collect();
        d.push(Seg::Close);
        d
    }
}

/// The groups of a table's points, in the order they first come up.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PointGroups {
    /// Each group's name; blank for the points in none.
    pub names: Vec<String>,
    /// Each point's group, as an index into `names`.
    pub of: Vec<usize>,
}

impl DataTable {
    /// The group each point of a scatter or bubble chart is in, one name per category; blank for a
    /// point in none. The other kinds ignore it. It is kept in `extra` under `groups` (JSON
    /// `data.groups`: a list of texts and `null`s), where a linked block read with that row puts
    /// it ([`ExtraRow::Groups`]). A missing row is all blank, a shorter one is padded with blanks,
    /// and entries past the last category are ignored.
    ///
    /// # Errors
    ///
    /// [`LayoutError::BadGroup`] when the row is not a list, or an entry is neither a text nor
    /// `null`.
    pub fn groups(&self) -> Result<Vec<String>, LayoutError> {
        let mut out = vec![String::new(); self.categories.len()];
        let bad = |category| LayoutError::BadGroup { category };
        let entries = match self.extra.get(ExtraRow::Groups.key()) {
            None => return Ok(out),
            Some(Value::Array(a)) => a,
            Some(_) => return Err(bad(0)),
        };
        for (i, v) in entries.iter().enumerate() {
            let name = match v {
                Value::Null => "",
                Value::String(s) => s,
                _ => return Err(bad(i)),
            };
            if let Some(slot) = out.get_mut(i) {
                name.clone_into(slot);
            }
        }
        Ok(out)
    }

    /// Sets the points' groups to `names` (see [`DataTable::groups`]); a row of blanks removes
    /// them.
    pub fn set_groups(&mut self, names: Vec<String>) {
        let key = ExtraRow::Groups.key();
        if names.iter().all(|n| n.trim().is_empty()) {
            self.extra.remove(key);
            return;
        }
        let list = names.into_iter().map(|n| if n.trim().is_empty() { Value::Null } else { Value::String(n) }).collect();
        self.extra.insert(key.into(), Value::Array(list));
    }

    /// The groups of the table's points, in the order they first come up: a chart's markers and
    /// colours follow it. A row that can't be read counts as none. Names are compared without the
    /// spaces around them.
    pub fn point_groups(&self) -> PointGroups {
        let row = self.groups().unwrap_or_else(|_| vec![String::new(); self.categories.len()]);
        let mut out = PointGroups::default();
        for name in &row {
            let name = name.trim();
            let at = out.names.iter().position(|n| n == name);
            out.of.push(at.unwrap_or(out.names.len()));
            if at.is_none() {
                out.names.push(name.to_owned());
            }
        }
        out
    }
}

impl ChartSpec {
    /// The names a colour set by hand ([`crate::StyleRef::cells`]) and [`crate::Paint::Series`]
    /// count: the series, and in a scatter or bubble chart the groups of its points
    /// ([`DataTable::point_groups`]).
    pub fn styled_names(&self) -> Vec<String> {
        if self.kind.is_points() { self.data.point_groups().names } else { self.data.series.iter().map(|s| s.name.clone()).collect() }
    }

    /// Keeps the colours set by hand in a scatter or bubble chart with its points and their groups
    /// after its table was replaced: `was` are the groups before, and `category` gives the new
    /// index of an old point, `None` when it is gone.
    ///
    /// The colour of one point stays on it, whichever group it is in now. A group's goes to the
    /// group of that name, or, when no point has the name any more, to a new group that all its
    /// points went to together: it was renamed. Else it is dropped, as is that of a point that is
    /// gone.
    pub(crate) fn points_follow(&mut self, was: &PointGroups, category: &dyn Fn(usize) -> Option<usize>) {
        let now = self.data.point_groups();
        self.style.cells.retain_mut(|c| {
            let to = match c.category {
                None => now.after(was, c.series, category).map(|j| (j, None)),
                Some(i) if was.of.get(i) == Some(&c.series) => category(i).and_then(|i| Some((*now.of.get(i)?, Some(i)))),
                Some(_) => None,
            };
            to.map(|to| (c.series, c.category) = to).is_some()
        });
    }
}

impl PointGroups {
    /// Which of these groups the one at `j` in `was`, the groups before an edit, is now (see
    /// [`ChartSpec::points_follow`]).
    fn after(&self, was: &PointGroups, j: usize, category: &dyn Fn(usize) -> Option<usize>) -> Option<usize> {
        let name = was.names.get(j)?;
        if let Some(k) = self.names.iter().position(|n| n == name) {
            return Some(k);
        }
        let points = was.of.iter().enumerate().filter(|(_, g)| **g == j);
        let mut to = points.filter_map(|(i, _)| self.of.get(category(i)?).copied());
        let first = to.next()?;
        let new = self.names.get(first).is_some_and(|n| !was.names.contains(n));
        (new && to.all(|g| g == first)).then_some(first)
    }
}
