//! Column keys, widths and the sections a grid layout reports.

use emath::Rect;
use smallvec::SmallVec;
use std::borrow::Cow;
use std::ops::Range;

/// Moves the toggle cells of a sub-row (`ItemSource::sub_row`) into its content: side by side in column order, each
/// its column's width, `indent` from the start edge of the first cell that is not a toggle cell, which then starts
/// after them. The toggle columns themselves stay empty in that row. `rtl` puts the start edge on the right. The
/// collection hit-tests a sub-row's toggles in these cells and the row draws them there.
pub fn sub_row_cells(cells: &mut [(ColumnKey, Rect)], is_toggle: impl Fn(&ColumnKey) -> bool, indent: f32, rtl: bool) {
    let Some(content) = cells.iter().position(|(key, _)| !is_toggle(key)) else { return };
    let start = cells[content].1;
    let mut at = if rtl { start.right() - indent } else { start.left() + indent };
    for (key, cell) in cells.iter_mut() {
        if !is_toggle(key) {
            continue;
        }
        let width = cell.width();
        let x = if rtl { at - width..=at } else { at..=at + width };
        *cell = Rect::from_x_y_ranges(x, cell.y_range());
        at += if rtl { -width } else { width };
    }
    let content = &mut cells[content].1;
    if rtl {
        content.max.x = at.max(content.min.x);
    } else {
        content.min.x = at.min(content.max.x);
    }
}

/// The key of a column; stable across reordering and resizing. It serializes as its name, or as its position for a
/// key made by [`ColumnKey::index`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct ColumnKey(KeyRepr);

#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum KeyRepr {
    Name(Cow<'static, str>),
    Position(u32),
}

impl ColumnKey {
    /// A key named `key`.
    pub const fn new(key: &'static str) -> Self {
        ColumnKey(KeyRepr::Name(Cow::Borrowed(key)))
    }

    /// A key named `name`, borrowed or owned: a column whose name is known only at run time (a metadata field). It
    /// equals the [`ColumnKey::new`] key of the same name.
    pub fn named(name: impl Into<Cow<'static, str>>) -> Self {
        ColumnKey(KeyRepr::Name(name.into()))
    }

    /// The key of the column at `column` in a sheet whose columns are numbered rather than named
    /// (`SheetLayout::lines`). Keys of equal positions are equal; no allocation.
    pub const fn index(column: u32) -> Self {
        ColumnKey(KeyRepr::Position(column))
    }

    /// The name of a key made by [`ColumnKey::new`]; `None` for a numbered key.
    pub fn as_str(&self) -> Option<&str> {
        match &self.0 {
            KeyRepr::Name(name) => Some(name),
            KeyRepr::Position(_) => None,
        }
    }

    /// The column's name or position as an automation key part.
    pub fn part(&self) -> Cow<'_, str> {
        match &self.0 {
            KeyRepr::Name(name) => Cow::Borrowed(name.as_ref()),
            KeyRepr::Position(column) => Cow::Owned(column.to_string()),
        }
    }

    /// The position a key made by [`ColumnKey::index`] holds; `None` for a named key.
    pub fn position(&self) -> Option<u32> {
        match self.0 {
            KeyRepr::Position(column) => Some(column),
            KeyRepr::Name(_) => None,
        }
    }
}

/// How wide a column is.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum ColumnWidth {
    /// The width of the widest cell.
    Content,
    /// The width of the widest cell of every `Even` column of the grid: the `Even` columns are all as wide as each
    /// other, a row of parameter cells whose captions differ in length.
    Even,
    /// The app's width.
    Fixed(f32),
    /// This many control heights; the owner that knows the control height resolves it with
    /// [`ColumnWidth::in_unit`] before the widths are computed.
    Controls(f32),
    /// As wide as a toggle cell: a control and the inline gap. The owner that knows the control size resolves it
    /// before the widths are computed.
    Toggle,
    /// A share of the remaining width, by weight.
    #[non_exhaustive]
    Fill {
        /// The column's weight among the `Fill` columns.
        weight: f32,
        /// The least the column's share goes down to, whatever its cells take at their least: a sidebar that keeps
        /// its buttons whole. The other `Fill` columns give up the difference.
        least: f32,
        /// The column's share goes below what its cells take at their least, down to `least`: its content is cut at
        /// the column's edge, so the other columns keep their room in a narrow window (`ColumnWidth::giving_way`).
        gives_way: bool,
    },
}

impl ColumnWidth {
    /// The width with `Controls(n)` turned into `Fixed(n * unit)`.
    pub fn in_unit(self, unit: f32) -> Self {
        match self {
            Self::Controls(count) => Self::Fixed(count * unit),
            other => other,
        }
    }

    /// A share of the remaining width with `weight` among the `Fill` columns.
    pub const fn fill(weight: f32) -> Self {
        Self::Fill { weight, least: 0.0, gives_way: false }
    }

    /// A share of the remaining width with `weight` among the `Fill` columns, never narrower than `least`.
    pub const fn fill_at_least(weight: f32, least: f32) -> Self {
        Self::Fill { weight, least, gives_way: false }
    }

    /// A `Fill` column whose share goes below what its cells take at their least (down to its own `least`), cut at its
    /// edge, so the other columns keep their room in a narrow window: a settings form beside a preview that must stay
    /// whole. Other kinds stay as they are.
    #[must_use]
    pub const fn giving_way(self) -> Self {
        match self {
            Self::Fill { weight, least, .. } => Self::Fill { weight, least, gives_way: true },
            other => other,
        }
    }

    /// Whether the column's share may go below what its cells take at their least (`giving_way`).
    pub const fn gives_way(self) -> bool {
        matches!(self, Self::Fill { gives_way: true, .. })
    }

    /// Whether the column's width comes from its cells: `Content` and `Even`.
    pub const fn from_cells(self) -> bool {
        matches!(self, Self::Content | Self::Even)
    }

    /// The least width the app gave the column: a `Fill` column's `least`, else none.
    pub const fn least(self) -> f32 {
        match self {
            Self::Fill { least, .. } => least,
            _ => 0.0,
        }
    }
}

/// One horizontal section of a grid layout: its rect, the columns it shows and their edges.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct GridSection {
    /// Relative to the viewport, like every rect of an `ItemLayout`.
    pub rect: Rect,
    /// The columns the section shows.
    pub columns: Range<u32>,
    /// The x of each column edge.
    pub edges: Vec<f32>,
}

impl GridSection {
    /// A section at `rect` showing `columns` with their edges.
    pub fn new(rect: Rect, columns: Range<u32>, edges: Vec<f32>) -> Self {
        Self { rect, columns, edges }
    }
}

/// The sections of a sheet layout, one per frozen area.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct GridView {
    /// The sections, in reading order.
    pub sections: SmallVec<[GridSection; 4]>,
}

impl GridView {
    /// A view of `sections`, in reading order.
    pub fn new(sections: impl IntoIterator<Item = GridSection>) -> Self {
        Self { sections: sections.into_iter().collect() }
    }
}
