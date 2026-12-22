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

/// The turn this pass's wheel asks for: `Some(true)` forward, `Some(false)` back. `at_edge` is the edge the view is
/// scrolled to (`Some(true)` the end, `Some(false)` the start, `None` neither) and `notch` the scroll a notch counts.
///
/// The share's `gathered` is the whole gesture's scroll in the view's points, so the rule needs nothing of its own
/// between passes. A negative scroll moves down the document, toward the next page. Line input turns each time the
/// gathered scroll reaches a multiple of `notch` in the share's direction, so two half notches turn once they add up
/// and a whole notch back turns back. Point input (a swipe and its momentum) turns once, when the gathered scroll
/// reaches `notch` either way, and turns back when it comes back a whole notch from there, to where the gesture
/// started. A turn needs the view at the edge it moves past, and a gesture that moved the view (the canvas marks it,
/// `Pointer::mark_wheel_moved`) does not turn: the pan that brought a long page to its edge does not run on into the
/// next one. `Stronger` uses the vertical axis on ties. Each pass supplies only its own wheel share; a second pass
/// without input has no turn to apply.
pub fn wheel_turn(wheel: &craft_behavior::Wheel, at_edge: Option<bool>, notch: f64, axis: TurnAxis) -> Option<bool> {
    if !(notch.is_finite() && notch > 0.0) {
        return None;
    }
    let horizontal = axis == TurnAxis::Stronger && wheel.gathered.x.abs() > wheel.gathered.y.abs();
    let (gathered, scroll) = if horizontal { (wheel.gathered.x, wheel.scroll.x) } else { (wheel.gathered.y, wheel.scroll.y) };
    let after = f64::from(gathered);
    let before = after - f64::from(scroll);
    if !(after.is_finite() && before.is_finite()) || after == before {
        return None;
    }
    let forward = after < before;
    // Along the share's direction, the crossed levels are from + 1 ..= to.
    let along = if forward { -1.0 } else { 1.0 };
    let (from, to) = ((along * before / notch).floor(), (along * after / notch).floor());
    let reached = match wheel.unit {
        craft_behavior::WheelUnit::Line => to > from,
        // A swipe crosses only its first notch or the starting point on its way back.
        _ => to > from && from <= 0.0 && to >= 0.0,
    };
    (reached && at_edge == Some(forward) && !wheel.moved).then_some(forward)
}
