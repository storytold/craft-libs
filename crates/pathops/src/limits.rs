//! How much work one operation may do before it is refused as
//! [`PathOpsError::TooComplex`](crate::PathOpsError::TooComplex).
//!
//! Every sweep the crate runs (booleans, normalize, area, offset, outline stroke, the planar maps of
//! Divide, Outline and the Shape Builder) reads the limits of its thread. [`with_limits`] sets them
//! for the operations run inside it. A star of 2,001 points whose every edge crosses most of the
//! others swept for about 25 seconds and took up to 4.5 GB before these limits; within the default
//! limits it is refused before its sweep, from the count of its lines' crossings ([`Limits::crossings`]).

use std::cell::Cell;

/// Default for [`Limits::sweep_work`]: the most work one sweep may do, counted as `linesweeper`
/// counts it (segment comparisons, position checks, one unit for every 16 segments a search of the
/// sweep line passes or probes, and the horizontal segments each step of a sweep line visits). A
/// release build does about 17 million a second. The same as craft-prepress's
/// `DEFAULT_MAX_SWEEP_WORK`.
pub const MAX_SWEEP_WORK: u64 = 100_000_000;

/// Default for [`Limits::sweep_output`]: the most output one sweep's topology may hold, in
/// `linesweeper`'s units (each output segment one unit plus one for each entry of its two winding
/// numbers), so about 2,000,000 output segments with single-entry windings. The same as
/// craft-prepress's `DEFAULT_MAX_TOPOLOGY_UNITS`.
pub const MAX_SWEEP_OUTPUT: usize = 6_000_000;

/// Default for [`Limits::elements`]: the most path elements (a move, a close and each segment) that
/// the paths given to one sweep may hold together, 524,288. Each element costs the sweep a few
/// hundred bytes before any work is counted.
pub const MAX_ELEMENTS: usize = 1 << 19;

/// Default for [`Limits::crossings`]: the most times the straight segments given to one sweep may
/// cross one another, 1,048,576, counted before the sweep from the pairs of segments whose bounds
/// overlap. The sweep would find each crossing again, at a cost of seconds and hundreds of megabytes
/// for a million of them.
pub const MAX_CROSSINGS: u64 = 1 << 20;

/// The limits an operation runs within. Fields past these are refused as
/// [`PathOpsError::TooComplex`](crate::PathOpsError::TooComplex); the result is then what the
/// operation's documentation says it gives on that error (an empty path for the forms that do not
/// return a `Result`). Start from [`Limits::default`] and change a limit with its `with_` method.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// The most work one sweep may do ([`MAX_SWEEP_WORK`]).
    pub sweep_work: u64,
    /// The most output one sweep's topology may hold ([`MAX_SWEEP_OUTPUT`]).
    pub sweep_output: usize,
    /// The most path elements one sweep may be given ([`MAX_ELEMENTS`]), and the most elements of a
    /// stroke's outline before it is swept.
    pub elements: usize,
    /// The most times the straight segments given to one sweep may cross one another ([`MAX_CROSSINGS`]),
    /// counted before the sweep. Lines that only touch, end on one another or lie along one line do not
    /// count, nor does a pair with a curve in it: the sweep's work limit bounds those.
    pub crossings: u64,
}

impl Limits {
    /// No limits at all: every sweep runs to its end, however long that takes.
    pub const UNBOUNDED: Limits = Limits { sweep_work: u64::MAX, sweep_output: usize::MAX, elements: usize::MAX, crossings: u64::MAX };

    /// These limits with [`Limits::sweep_work`] set to `work`.
    #[must_use]
    pub const fn with_sweep_work(self, work: u64) -> Self {
        Limits { sweep_work: work, ..self }
    }

    /// These limits with [`Limits::sweep_output`] set to `units`.
    #[must_use]
    pub const fn with_sweep_output(self, units: usize) -> Self {
        Limits { sweep_output: units, ..self }
    }

    /// These limits with [`Limits::elements`] set to `elements`.
    #[must_use]
    pub const fn with_elements(self, elements: usize) -> Self {
        Limits { elements, ..self }
    }

    /// These limits with [`Limits::crossings`] set to `crossings`.
    #[must_use]
    pub const fn with_crossings(self, crossings: u64) -> Self {
        Limits { crossings, ..self }
    }
}

impl Default for Limits {
    fn default() -> Self {
        Limits { sweep_work: MAX_SWEEP_WORK, sweep_output: MAX_SWEEP_OUTPUT, elements: MAX_ELEMENTS, crossings: MAX_CROSSINGS }
    }
}

thread_local! {
    static LIMITS: Cell<Limits> = Cell::new(Limits::default());
}

/// The limits the operations of this thread run within now: those of the innermost [`with_limits`],
/// else [`Limits::default`].
pub fn limits() -> Limits {
    LIMITS.with(Cell::get)
}

/// Runs `f` with the operations of this thread held to `limits`, and gives the limits before back
/// afterwards, also when `f` panics.
pub fn with_limits<R>(limits: Limits, f: impl FnOnce() -> R) -> R {
    struct Restore(Limits);
    impl Drop for Restore {
        fn drop(&mut self) {
            LIMITS.with(|l| l.set(self.0));
        }
    }
    let _restore = Restore(LIMITS.with(|l| l.replace(limits)));
    f()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_are_set_inside_and_given_back_after() {
        let low = Limits::default().with_sweep_work(10);
        assert_eq!(limits(), Limits::default());
        let inside = with_limits(low, || (limits(), with_limits(Limits::UNBOUNDED, limits), limits()));
        assert_eq!(inside, (low, Limits::UNBOUNDED, low));
        assert_eq!(limits(), Limits::default());
    }

    #[test]
    fn limits_are_given_back_when_the_operation_panics() {
        let low = Limits::default().with_elements(1);
        let caught = std::panic::catch_unwind(|| with_limits(low, || std::panic::panic_any("inside")));
        assert!(caught.is_err());
        assert_eq!(limits(), Limits::default());
    }
}
