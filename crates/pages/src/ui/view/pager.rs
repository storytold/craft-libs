//! Recovering distinct wheel messages behind a routed page turn.

/// A notch as the device sent it, less the rounding of scaling it by the user's line speed and back.
const WHOLE_LINE: f32 = 0.999;

/// Recover the number of separate Windows-style wheel messages from an already routed turn. An accelerated
/// message is one step, irrespective of its magnitude. Mixed batches retain the wheel service's single turn.
pub(super) fn whole_line_events(ctx: &egui::Context, forward: bool) -> Option<usize> {
    use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase};
    // Copied out first: reading the user's wheel speed takes a context lock that `ctx.input` already holds.
    let events = ctx.input(|input| input.raw.events.clone());
    let mut count = 0;
    for event in &events {
        if let Event::MouseWheel { unit, delta, modifiers, phase, source } = event {
            if *unit != MouseWheelUnit::Line
                || *modifiers != Modifiers::NONE
                || *phase != TouchPhase::Move
                || !matches!(source, MouseWheelSource::Unknown | MouseWheelSource::Wheel)
                || delta.x != 0.0
                || !delta.y.is_finite()
                || craft_ui::runtime::egui::input::unscaled_wheel_delta(ctx, *unit, *delta, modifiers).y.abs() < WHOLE_LINE
                || (delta.y < 0.0) != forward
            {
                return None;
            }
            count += 1;
        }
    }
    (count > 0).then_some(count)
}
