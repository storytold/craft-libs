//! `request_repaint_after`, the one timed wake, and the immediate repaint request every other caller goes through.

use egui::Context;

/// Asks for one more pass after this one. The repaint cause names the caller.
#[track_caller]
pub(crate) fn request(ctx: &Context) {
    // A transport or worker may wake this context while its UI thread owns the pass state.
    if crate::runtime::frame::running(ctx).is_some() {
        crate::runtime::replay::note_unsettled(ctx);
    }
    ctx.request_repaint();
}

/// Asks for a pass of `viewport` at once. The repaint cause names the caller.
#[track_caller]
pub(crate) fn request_of(ctx: &Context, viewport: egui::ViewportId) {
    // A transport or worker may wake this context while its UI thread owns the pass state.
    if crate::runtime::frame::running(ctx).is_some() {
        crate::runtime::replay::note_unsettled(ctx);
    }
    ctx.request_repaint_of(viewport);
}

/// Asks for a pass of one viewport from code that runs outside a pass: a worker when its job ends, a tool whose result
/// arrives later. It holds the context, not the pass, so code keeps a waker instead of a `Context`; cloning is cheap.
#[derive(Clone)]
pub struct Waker {
    ctx: Context,
    viewport: egui::ViewportId,
}

impl Waker {
    /// A waker of the viewport the running pass belongs to.
    pub fn of_pass(ctx: &Context) -> Self {
        Waker { ctx: ctx.clone(), viewport: super::pass::current_viewport(ctx) }
    }

    /// Asks for a pass of the waker's viewport at once.
    #[track_caller]
    pub fn wake(&self) {
        request_of(&self.ctx, self.viewport);
    }
}

impl std::fmt::Debug for Waker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Waker").field("viewport", &self.viewport).finish_non_exhaustive()
    }
}

/// Asks for one pass of `viewport` after `seconds`; the earliest request of a frame wins.
pub(crate) fn request_after(ctx: &Context, viewport: egui::ViewportId, seconds: f64) {
    crate::runtime::replay::note_wake_in(ctx, seconds);
    ctx.request_repaint_after_for(std::time::Duration::from_secs_f64(seconds.max(0.0)), viewport);
}

/// The animation time that makes egui's own animations jump; zero turns motion off.
pub(crate) fn animation_time(ctx: &Context) -> f32 {
    ctx.global_style().animation_time
}
