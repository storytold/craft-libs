//! Wheel page turns along a chosen axis.

/// Which wheel axis decides whether the page turns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum TurnAxis {
    /// Reads the vertical axis.
    #[default]
    Vertical,
    /// Reads the larger axis.
    Stronger,
}

/// Whether this pass's wheel turns the page forward or back along `axis`, without carrying input between passes.
pub fn wheel_turn(wheel: &craft_behavior::Wheel, at_edge: Option<bool>, notch: f64, axis: TurnAxis) -> Option<bool> {
    let _ = (wheel, at_edge, notch, axis);
    todo!("cv.F8")
}
