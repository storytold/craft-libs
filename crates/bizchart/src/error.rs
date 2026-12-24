//! Errors from [`crate::layout`] and [`crate::round_preserving_total`].

use std::fmt;

use crate::FormatProblem;
use crate::spec::Kind;

/// Why a chart could not be laid out, or numbers could not be rounded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LayoutError {
    /// More than [`crate::MAX_CATEGORIES`] categories.
    TooManyCategories,
    /// More than [`crate::MAX_SERIES`] series.
    TooManySeries,
    /// The chart would have more than [`crate::MAX_LABELS`] labels.
    TooManyLabels,
    /// A value is NaN or infinite. `round_preserving_total` reports `series: 0`.
    NonFiniteValue {
        /// Series index.
        series: usize,
        /// Category (or input) index.
        index: usize,
    },
    /// A series has a different number of values than there are categories.
    RaggedSeries {
        /// Series index.
        series: usize,
    },
    /// The frame, or the plot area left inside it, has no positive finite size.
    BadFrame,
    /// A 100% chart has a negative value.
    NegativeInPercent {
        /// Series index.
        series: usize,
        /// Category index.
        index: usize,
    },
    /// `decimals` is above [`crate::MAX_DECIMALS`].
    DecimalsOutOfRange,
    /// A number format in the label options is invalid.
    BadNumberFormat {
        /// True for the share format (`labels.format_pct`), false for `labels.format_abs`.
        percent: bool,
        /// What is wrong with it.
        problem: FormatProblem,
    },
    /// `style.label_size` is not finite, or outside
    /// [`crate::MIN_LABEL_SIZE`]`..=`[`crate::MAX_LABEL_SIZE`] points.
    LabelSizeOutOfRange,
    /// The colour of `style.cells[cell]` is invalid: a theme tint that is not finite or is
    /// outside `-1..=1`. An index past `style.cells` names a waterfall colour, as its
    /// [`crate::Paint::Custom`] does: `cells.len()` for `style.waterfall.up`, `+ 1` for `down`,
    /// `+ 2` for `total`.
    BadColor {
        /// Index into `style.cells`, or past it for `style.waterfall`.
        cell: usize,
    },
    /// A value is too large to lay out or round exactly.
    ValueTooLarge,
    /// The width of `category`'s column in a unit Mekko (the widths row, `data.widths`) is neither
    /// `null` nor a finite number that isn't negative, or the row is not a list. A row that is not a
    /// list reports category 0.
    BadColumnWidth {
        /// Category index.
        category: usize,
    },
    /// A unit Mekko has a negative value. (A percent Mekko reports
    /// [`LayoutError::NegativeInPercent`], as the other 100% kinds do.)
    NegativeInMekko {
        /// Series index.
        series: usize,
        /// Category index.
        index: usize,
    },
    /// The entry of `category` in the groups row (`data.groups`) is neither a text nor `null`, or the
    /// row is not a list. A row that is not a list reports category 0.
    BadGroup {
        /// Category index.
        category: usize,
    },
    /// A scatter or bubble chart's points are in more than [`crate::MAX_SERIES`] groups.
    TooManyGroups,
    /// A scatter or bubble chart has fewer series than it needs: X values, Y values and, for a
    /// bubble chart, sizes.
    MissingSeries {
        /// How many it needs ([`Kind::needs_series`]).
        needs: usize,
    },
    /// The marker or bubble size (`markers`) is out of range: see [`crate::Markers`].
    BadMarkers,
    /// The width of `series`' line in a line chart ([`crate::LineStyle::width`]) is not finite, or
    /// is outside `0..=`[`crate::MAX_LINE_PT`].
    BadLineWidth {
        /// Series index.
        series: usize,
    },
    /// The range or the step of a scatter or bubble chart's axis is not finite, its `min` is not
    /// below its `max`, or its step is not above 0.
    BadAxisRange,
    /// This build cannot lay out this chart kind yet.
    UnsupportedKind(Kind),
    /// The spec's `v` is not [`crate::SPEC_VERSION`].
    UnsupportedVersion(u32),
    /// Two categories, or two series, have the same name (compared exactly). Blank category
    /// names (empty or only whitespace) may repeat, as may the names of a scatter or bubble chart's
    /// points; blank series names may not. Exactly one of the two indices is set: the later of the
    /// two clashing names.
    DuplicateName {
        /// Index of a category whose name repeats an earlier category's.
        category: Option<usize>,
        /// Index of a series whose name repeats an earlier series'.
        series: Option<usize>,
    },
}

impl fmt::Display for LayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyCategories => {
                write!(f, "too many categories (at most {})", crate::MAX_CATEGORIES)
            }
            Self::TooManySeries => write!(f, "too many series (at most {})", crate::MAX_SERIES),
            Self::TooManyLabels => write!(f, "too many labels (at most {})", crate::MAX_LABELS),
            Self::NonFiniteValue { series, index } => {
                write!(f, "value {index} of series {series} is not a finite number")
            }
            Self::RaggedSeries { series } => {
                write!(f, "series {series} does not have one value per category")
            }
            Self::BadFrame => write!(f, "the chart frame has no positive finite size"),
            Self::NegativeInPercent { series, index } => write!(f, "value {index} of series {series} is negative, which a 100% chart cannot show"),
            Self::DecimalsOutOfRange => {
                write!(f, "decimals must be in 0..={}", crate::MAX_DECIMALS)
            }
            Self::BadNumberFormat { percent, problem } => {
                let which = if *percent { "share number format (formatPct)" } else { "number format (formatAbs)" };
                match problem {
                    FormatProblem::Decimals => write!(f, "the {which} has more than {} decimals", crate::MAX_DECIMALS),
                    FormatProblem::Magnitude if *percent => {
                        write!(f, "the {which} must have magnitude 0")
                    }
                    FormatProblem::Magnitude => {
                        write!(f, "the {which} needs a magnitude that is a multiple of 3 in -{m}..={m}", m = crate::MAX_MAGNITUDE)
                    }
                    FormatProblem::Separator => write!(
                        f,
                        "the {which} has a separator that is a letter, digit, control \
                         character, sign or bracket"
                    ),
                    FormatProblem::SameSeparators => write!(f, "the {which} uses the same decimal and thousands separator"),
                    FormatProblem::AffixTooLong => write!(f, "the {which} has a prefix or suffix over {} characters", crate::MAX_AFFIX_CHARS),
                }
            }
            Self::LabelSizeOutOfRange => {
                write!(f, "label size must be a finite number of points in {}..={}", crate::MIN_LABEL_SIZE, crate::MAX_LABEL_SIZE)
            }
            Self::BadColor { cell } => write!(
                f,
                "the colour of style.cells[{cell}] (or, past the cells, of style.waterfall's up, \
                 down and total) has a tint that is not a number in -1..=1"
            ),
            Self::ValueTooLarge => write!(f, "a value is too large to lay out or round exactly"),
            Self::BadColumnWidth { category } => {
                write!(f, "the column width of category {category} must be empty or a number that isn't negative")
            }
            Self::NegativeInMekko { series, index } => write!(f, "value {index} of series {series} is negative, which a Mekko chart cannot show"),
            Self::BadGroup { category } => write!(f, "the group of point {category} must be a text or empty"),
            Self::TooManyGroups => write!(f, "the points are in too many groups (at most {})", crate::MAX_SERIES),
            Self::MissingSeries { needs: 3 } => write!(f, "a bubble chart needs three series: its points' X values, Y values and sizes"),
            Self::MissingSeries { .. } => write!(f, "a scatter chart needs two series: its points' X values and Y values"),
            Self::BadMarkers => write!(
                f,
                "a marker is 0 to {} pt wide, and the largest bubble above 0 and at most {} of the chart's shorter side",
                crate::MAX_MARKER_PT,
                crate::MAX_BUBBLE_SHARE
            ),
            Self::BadLineWidth { series } => write!(f, "the line of series {series} needs a width in 0..={} pt", crate::MAX_LINE_PT),
            Self::BadAxisRange => write!(f, "an axis needs a finite min below a finite max and a step above 0"),
            Self::UnsupportedKind(kind) => {
                write!(f, "chart kind {kind:?} is not supported by this build")
            }
            Self::DuplicateName { category, series } => match (category, series) {
                (Some(i), _) => write!(f, "category {i} has the same name as an earlier category"),
                (None, Some(j)) => write!(f, "series {j} has the same name as an earlier series"),
                (None, None) => write!(f, "two names clash"),
            },
            Self::UnsupportedVersion(v) => write!(f, "unsupported ChartSpec version {v}: this build reads version {}", crate::SPEC_VERSION),
        }
    }
}

impl std::error::Error for LayoutError {}
