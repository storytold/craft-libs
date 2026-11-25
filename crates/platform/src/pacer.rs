//! Spacing of browser downloads: one click at least [`GAP_MS`] after the one before.

/// The least time between two download clicks, in milliseconds.
pub const GAP_MS: f64 = 125.0;

/// Books download clicks one gap apart. The first click waits 0.
#[derive(Clone, Debug)]
pub struct Pacer {
    #[allow(dead_code)] // P3(platform-w3): pf.C6
    next_ms: f64,
}

impl Pacer {
    /// A pacer with no click booked.
    pub const fn new() -> Self {
        Pacer { next_ms: f64::NEG_INFINITY }
    }

    /// The delay in milliseconds before the next click at `now_ms`; books that click's slot.
    pub fn reserve(&mut self, now_ms: f64) -> f64 {
        let _ = now_ms;
        todo!("pf.C6")
    }
}

impl Default for Pacer {
    fn default() -> Self {
        Pacer::new()
    }
}
