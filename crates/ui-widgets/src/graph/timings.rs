//! Native fixture measurements on the graph's UI thread.
use std::{cell::Cell, time::Duration};

/// Time spent inside graph component callbacks during a fixture frame.
#[derive(Clone, Copy, Default)]
#[non_exhaustive]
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

pub(super) struct Span<'a> {
    frame: &'a Cell<FrameWork>,
    start: crate::runtime::motion::Instant,
    field: fn(&mut FrameWork) -> &mut Duration,
}

pub(super) fn span(frame: Option<&Cell<FrameWork>>, field: fn(&mut FrameWork) -> &mut Duration) -> Option<Span<'_>> {
    frame.map(|frame| Span { frame, start: crate::runtime::motion::now(), field })
}

impl Drop for Span<'_> {
    fn drop(&mut self) {
        let mut work = self.frame.get();
        *(self.field)(&mut work) += self.start.elapsed();
        self.frame.set(work);
    }
}
