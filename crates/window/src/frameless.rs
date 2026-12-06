//! The geometry that keeps a frameless window inside its work area: where a parked maximize belongs, and how far short of
//! an auto-hidden taskbar it stops.

/// A rect in desktop coordinates: `(left, top, right, bottom)`, right and bottom exclusive.
#[allow(dead_code)] // P3(chrome-w1): ch.F2
type Rect = (i32, i32, i32, i32);

/// A monitor edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // P3(chrome-w1): ch.F2
pub(crate) enum Edge {
    /// The left edge.
    Left,
    /// The top edge.
    Top,
    /// The right edge.
    Right,
    /// The bottom edge.
    Bottom,
}

/// The rect to move a maximize to so it stays inside the work area on every edge, plus the resize border it was parked
/// with, or `None` when it already does or `rect` is not parked at its maximize place. `monitor` is the monitor's full
/// rect and `work` its work area.
#[allow(dead_code)] // P3(chrome-w1): ch.F2
pub(crate) fn clamped_rect(rect: Rect, monitor: Rect, work: Rect) -> Option<Rect> {
    let _ = (rect, monitor, work);
    todo!("ch.F2")
}

/// A maximize that covers its monitor, trimmed to stop one pixel short of the monitor on each of the `taskbars` edges
/// where the work area reaches the monitor's edge. `None` when `rect` does not cover the monitor or nothing is trimmed.
#[allow(dead_code)] // P3(chrome-w1): ch.F2
pub(crate) fn short_of_autohide_taskbars(rect: Rect, monitor: Rect, work: Rect, taskbars: &[Edge]) -> Option<Rect> {
    let _ = (rect, monitor, work, taskbars);
    todo!("ch.F2")
}

/// The edge of `monitor` that a taskbar with the rect `taskbar` sits on, or `None` when the taskbar does not overlap the
/// monitor.
#[allow(dead_code)] // P3(chrome-w1): ch.F2
pub(crate) fn taskbar_edge(taskbar: Rect, monitor: Rect) -> Option<Edge> {
    let _ = (taskbar, monitor);
    todo!("ch.F2")
}

/// Whether `rect` reaches every edge of `monitor`, which the shell treats as a full-screen app.
#[allow(dead_code)] // P3(chrome-w1): ch.F2
pub(crate) fn covers(rect: Rect, monitor: Rect) -> bool {
    let _ = (rect, monitor);
    todo!("ch.F2")
}
