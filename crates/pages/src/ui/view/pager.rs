//! Recovering distinct wheel messages behind a routed page turn.

/// Recover the number of separate wheel messages from an already routed turn. An accelerated message is one step,
/// irrespective of its magnitude. So is one shorter than a line when the system says that a wheel sent it: macOS
/// reports a slow notch as a fraction of a line. Where the system does not say, a fraction can be part of a finer
/// device's notch, so it keeps the wheel service's gathering. Mixed batches retain the service's single turn.
pub(super) fn whole_line_events(ctx: &egui::Context, forward: bool) -> Option<usize> {
    use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase};
    ctx.input(|input| {
        let mut count = 0;
        for event in &input.raw.events {
            if let Event::MouseWheel { unit, delta, modifiers, phase, source } = event {
                if *unit != MouseWheelUnit::Line
                    || *modifiers != Modifiers::NONE
                    || *phase != TouchPhase::Move
                    || !matches!(source, MouseWheelSource::Unknown | MouseWheelSource::Wheel)
                    || delta.x != 0.0
                    || !delta.y.is_finite()
                    || delta.y == 0.0
                    || (delta.y.abs() < 1.0 && *source != MouseWheelSource::Wheel)
                    || (delta.y < 0.0) != forward
                {
                    return None;
                }
                count += 1;
            }
        }
        (count > 0).then_some(count)
    })
}
