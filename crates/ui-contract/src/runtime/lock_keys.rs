//! The state of the lock keys, read from the platform once per pass.
//!
//! The key events carry presses, not whether a lock is on. `craft_window::caps_lock` is the platform query; this
//! service asks it once in a pass, so everything in the pass reads the same answer. Injected input can hold the lock
//! on or off in place of the platform (`WindowHost::set_caps_lock`).

use crate::runtime::inputs::Input;
use crate::runtime::memory::{global, with_session};
use crate::runtime::windows::WindowHost;
use egui::Context;

#[derive(Clone, Default)]
struct Reading {
    pass: Option<u64>,
    caps: bool,
}

/// Whether Caps Lock is on in this pass: the state injected input holds, else the platform's.
#[doc(hidden)]
pub fn caps_lock(ctx: &Context) -> bool {
    let on = caps_on(ctx);
    crate::runtime::replay::note_input(ctx, if on { Input::CapsOn } else { Input::CapsOff });
    on
}

/// `caps_lock` without noting the read.
pub(crate) fn caps_on(ctx: &Context) -> bool {
    if let Some(on) = crate::runtime::egui::injected::caps_lock(ctx) {
        return on;
    }
    let pass = ctx.cumulative_pass_nr();
    with_session(ctx, global("craft-ui lock keys", ()), |reading: &mut Reading| {
        if reading.pass != Some(pass) {
            *reading = Reading { pass: Some(pass), caps: craft_window::caps_lock(WindowHost::of(ctx).shell().backend) };
        }
        reading.caps
    })
}

/// Whether the platform has been asked for a lock state in this context.
#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) fn queried(ctx: &Context) -> bool {
    crate::runtime::memory::MemoryStage::peek_session::<Reading>(ctx, global("craft-ui lock keys", ())).pass.is_some()
}
