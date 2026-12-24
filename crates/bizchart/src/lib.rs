//! Layout engine for business charts in the ArtCraft apps.
//!
//! [`layout`] turns a [`ChartSpec`] into a [`DisplayList`]: rectangles, lines, markers, paths and
//! text anchors in points, with the origin at the top left of the chart frame. The app draws the list
//! with its own renderer, maps each [`Paint`] to a theme colour, and supplies the fonts and number
//! formatting through [`TextMeasurer`] and [`NumberFormatter`]. The layout never measures or
//! formats text itself. [`NumberFormat::apply`] is a reference formatter an app may call from
//! its `NumberFormatter`, so every app writes a chart's numbers alike.
//!
//! [`round_preserving_total`] rounds a list of numbers so the rounded parts add up to the rounded
//! total; share labels use it when [`LabelOptions::sum_to_total`] is set.
//!
//! Every input limit is reported as a [`LayoutError`]; nothing in this crate panics.
//!
//! ```
//! use craft_bizchart::{
//!     layout, ChartSpec, DataTable, Kind, Prim, Separators, Series, TextMeasurer, TextRole,
//! };
//!
//! struct Measure;
//! impl TextMeasurer for Measure {
//!     fn measure(&self, text: &str, _role: TextRole) -> (f64, f64) {
//!         (6.0 * text.chars().count() as f64, 10.0)
//!     }
//! }
//!
//! let data = DataTable::new(
//!     vec!["2025".into(), "2026".into()],
//!     vec![
//!         Series::new("North", vec![Some(4.0), Some(5.0)]),
//!         Series::new("South", vec![Some(2.0), None]),
//!     ],
//! );
//! let spec = ChartSpec::new(Kind::StackedColumn, data);
//! // `Separators` is the crate's reference number formatter, here with English separators.
//! let list = layout(&spec, 300.0, 200.0, &Separators::default(), &Measure)?;
//! let rects = list.prims.iter().filter(|p| matches!(p, Prim::Rect { .. })).count();
//! assert_eq!(rects, 3); // the `None` value draws nothing
//! # Ok::<(), craft_bizchart::LayoutError>(())
//! ```

#![warn(missing_docs)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod axes;
mod color;
mod display;
mod error;
mod format;
mod layout;
mod line;
mod points;
mod round;
mod spec;
mod waterfall;

pub use axes::{Axes, AxisSide, MAX_TICKS, Scale, ValueAxis};
pub use color::{BadRgb, ColorSpec, Rgb, ThemeColor, contrasting_text};
pub use display::{Anchor, Area, Backdrop, DisplayList, LineRef, Paint, Prim, Seg, Stroke, TextRole, Warning};
pub use error::LayoutError;
pub use format::{FormatProblem, MAX_AFFIX_CHARS, MAX_MAGNITUDE, NegativeStyle, NumberFormat, Separators, SignStyle};
pub use layout::layout;
pub use line::{LINE_PT, LineStyle, MAX_LINE_PT, Missing};
pub use points::{MAX_BUBBLE_SHARE, MAX_MARKER_PT, MAX_POINT_LABELS, MarkerShape, Markers, PointGroups, SizeBy};
pub use round::round_preserving_total;
pub use spec::{
    BlockLayout, CategoryNames, CellStyle, ChartSpec, DataTable, Decoration, ExtraRow, Kind, LINK_NAME_PREFIX, LabelOptions, LinkRecord, LinkSource,
    Orientation, SegmentOrder, Series, SeriesLabelPlacement, SeriesNames, StyleRef, is_link_id,
};
pub use waterfall::{Edge, Ground, StepRole, StepRounding, TotalCell, Waterfall, WaterfallColors};

/// The `ChartSpec` schema version this build reads and writes.
pub const SPEC_VERSION: u32 = 1;

/// The most categories a chart may have.
pub const MAX_CATEGORIES: usize = 500;
/// The most series a chart may have.
pub const MAX_SERIES: usize = 100;
/// The most labels a chart may have: segment labels (when on), category labels, total labels
/// (when on) and series labels (when shown), counted from the spec before any is fitted.
pub const MAX_LABELS: usize = 50_000;
/// The largest `decimals` that label options and [`round_preserving_total`] accept.
pub const MAX_DECIMALS: u8 = 6;
/// The smallest `style.labelSize`, in points.
pub const MIN_LABEL_SIZE: f64 = 4.0;
/// The largest `style.labelSize`, in points.
pub const MAX_LABEL_SIZE: f64 = 72.0;

/// Formats numbers for labels. The app implements it with its own locale, usually by calling
/// [`NumberFormat::apply`] with its locale's [`Separators`]; `Separators` itself implements it
/// that way.
pub trait NumberFormatter {
    /// Formats `v` as `format` says. [`layout`] always passes a valid format with `decimals`
    /// set: [`LabelOptions::format_abs`] for values, totals and the numbers on an axis (with the
    /// decimals its step needs), [`LabelOptions::format_pct`] for shares. A share arrives already in percent (in `0..=100` unless its category mixes
    /// positive and negative values) and already rounded to `decimals` (on its own, as
    /// [`NumberFormat::apply`] rounds, or with [`round_preserving_total`] when
    /// [`LabelOptions::sum_to_total`] is set), and the share format carries the percent sign (by
    /// default its `suffix` is `%`).
    fn format(&self, v: f64, format: &NumberFormat) -> String;
}

/// Measures label text. The app implements it with its own fonts.
pub trait TextMeasurer {
    /// Returns `(width, height)` of `text` in points, as drawn for `role`.
    ///
    /// `text` may hold several lines, split at `\n` (the crate turns `\r\n` and `\r` into
    /// `\n` first): a category or series name typed with line breaks, or a number format whose
    /// prefix or suffix has one. Measure the whole block as the app will draw it: the widest
    /// line's width and the height of all the lines with their spacing. Bands, fitting and
    /// placement use that block.
    ///
    /// A negative or non-finite size makes that label count as not fitting, so it is omitted:
    /// the only case in which a label is left out (see [`layout`]).
    fn measure(&self, text: &str, role: TextRole) -> (f64, f64);
}
