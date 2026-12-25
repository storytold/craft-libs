//! The time grid a timeline snaps to and draws: lines by level, snapping cells, bars and phrases.

use crate::time::{Tick, TimeRange};

/// One grid line.
///
/// Level 0 is the coarsest (the bar) and ranks above finer levels.
#[derive(Clone, Debug, PartialEq)]
pub struct Division {
    /// Where the line stands.
    pub at: Tick,
    /// The line's level; 0 is the coarsest.
    pub level: u8,
    /// The line's label, when it has one.
    pub label: Option<String>,
}

impl Division {
    /// A line at `at` of `level`, with no label.
    pub fn new(at: Tick, level: u8) -> Self {
        Self { at, level, label: None }
    }

    /// The line labelled `label`.
    pub fn label(self, label: impl Into<String>) -> Self {
        Self { label: Some(label.into()), ..self }
    }
}

/// A run of level-0 cells the divisions group, such as four bars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Phrase {
    /// The cells the phrase covers.
    pub range: TimeRange,
    /// Whether the phrase is shaded; every second phrase is.
    pub shaded: bool,
}

impl Phrase {
    /// A phrase over `range`, shaded or not.
    pub fn new(range: TimeRange, shaded: bool) -> Self {
        Self { range, shaded }
    }
}

/// The grid of a timeline: where its lines stand and which cell holds a time. Shared as `Arc<dyn TimeDivisions>`.
pub trait TimeDivisions: Send + Sync {
    /// The lines in `range`, down to the finest level whose lines stand at least `min_gap` points apart at
    /// `points_per_second`. A line carries a label only where labelled lines stand at least `label_room` points apart:
    /// the ruler passes the room its labels take from its own type; a caller that draws no labels (the view's grid)
    /// passes `f32::INFINITY`, which labels none.
    fn lines(&self, range: TimeRange, points_per_second: f64, min_gap: f32, label_room: f32) -> Vec<Division>;

    /// The snapping cell holding `t`.
    fn cell_at(&self, t: Tick) -> TimeRange;

    /// The level-0 cell (the bar) holding `t`.
    fn major_at(&self, t: Tick) -> TimeRange;

    /// Every phrase that overlaps `range`, in time order, including one that starts before `range`; none by default.
    fn phrases(&self, range: TimeRange) -> Vec<Phrase> {
        let _ = range;
        Vec::new()
    }
}
