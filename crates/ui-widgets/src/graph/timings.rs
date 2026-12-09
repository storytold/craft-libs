//! Native fixture measurements on the graph's UI thread.
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

/// Time spent inside graph component callbacks during a fixture frame.
#[derive(Clone, Copy, Default)]
pub struct FrameWork {
    /// Synchronizing the graph's spatial indices and cached curves.
    pub geometry: Duration,
    /// Querying visible wires and declaring their pointer hit shapes.
    pub wire_hits: Duration,
    /// Recording strokes for visible wires.
    pub wire_paint: Duration,
    /// Painting visible nodes, including inline controls.
    pub node_paint: Duration,
    /// Declaring named port nodes, before the runtime builds the AccessKit tree.
    pub port_access: Duration,
}

thread_local! {
    static FRAME: Cell<Option<FrameWork>> = const { Cell::new(None) };
}

/// Run a single native fixture frame with callback timing enabled.
pub fn measure(frame: impl FnOnce()) -> FrameWork {
    FRAME.set(Some(FrameWork::default()));
    frame();
    FRAME.take().unwrap_or_default()
}

pub(super) fn start() -> Option<Instant> {
    FRAME.get().map(|_| Instant::now())
}

pub(super) fn record(start: Option<Instant>, field: fn(&mut FrameWork) -> &mut Duration) {
    if let Some(start) = start {
        let elapsed = start.elapsed();
        FRAME.update(|frame| {
            frame.map(|mut work| {
                *field(&mut work) += elapsed;
                work
            })
        });
    }
}

pub(super) struct Span(Option<Instant>, fn(&mut FrameWork) -> &mut Duration);

pub(super) fn span(field: fn(&mut FrameWork) -> &mut Duration) -> Span {
    Span(start(), field)
}

impl Drop for Span {
    fn drop(&mut self) {
        record(self.0, self.1);
    }
}
