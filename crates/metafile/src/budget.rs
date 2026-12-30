//! The work one file may ask for beyond reading its records: building brush tiles, combining
//! bitmaps with raster operations and masks, combining clip shapes, cutting items to an EMF+ clip,
//! and copying a stored EMF+ path, image or nested picture each time it is drawn. All of it is
//! charged to one running total, so many small requests are held to the same limit as one large one.
//! Nested metafiles draw on the total of the file that holds them. The total grows with the chunks of
//! the file ([`crate::Limits`]).

use std::cell::Cell;

/// Steps of work for each chunk of a file: a step is a pixel written or a pair of path segments
/// compared.
pub(crate) const MAX_WORK: u64 = 1 << 28;

thread_local! {
    /// The steps left for the file being parsed on this thread.
    static WORK_LEFT: Cell<u64> = const { Cell::new(MAX_WORK) };
}

/// Starts a file's work budget (`MAX_WORK` a chunk for every parse outside the tests).
pub(crate) fn start(work: u64) {
    WORK_LEFT.with(|w| w.set(work));
}

/// Runs `work` with an allowance of `most` steps, or what is left when that is less, and takes the
/// steps it used from the budget.
pub(crate) fn within<T>(most: usize, work: impl FnOnce(&mut usize) -> T) -> T {
    let most = WORK_LEFT.with(|w| usize::try_from(w.get()).map_or(most, |left| most.min(left)));
    let mut left = most;
    let out = work(&mut left);
    spend(most.saturating_sub(left));
    out
}

/// The steps left.
pub(crate) fn left() -> u64 {
    WORK_LEFT.with(Cell::get)
}

/// Whether the budget is used up.
pub(crate) fn empty() -> bool {
    left() == 0
}

/// Takes `steps` from the budget, or all that is left when that is less: false then.
pub(crate) fn spend_all(steps: usize) -> bool {
    spend(steps) || {
        start(0);
        false
    }
}

/// Takes `steps` from the budget. False, with nothing taken, when less than that is left.
pub(crate) fn spend(steps: usize) -> bool {
    WORK_LEFT.with(|w| {
        let left = u64::try_from(steps).ok().and_then(|n| w.get().checked_sub(n));
        if let Some(left) = left {
            w.set(left);
        }
        left.is_some()
    })
}
