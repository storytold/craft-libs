//! The order in which requests that can undo each other were made: a reveal and a scroll reset.

use std::sync::atomic::{AtomicU64, Ordering};

/// When a request was made, against every other request of the process. Requests that wait for a later pass, or that one
/// scroll owner hands to the next, keep the moment they were made, so the newest one counts wherever they arrive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Moment(u64);

impl Moment {
    /// This moment: later than every one taken before it, and than the default, which is before all of them.
    pub(crate) fn now() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Moment(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}
