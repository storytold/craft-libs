//! Per-viewport frame and pass counters and the viewport list.

use crate::runtime::env::Env;
use crate::runtime::frame;
use egui::{Context, Plugin, RawInput, ViewportId};

/// The pass number of `viewport`; it counts every pass, discard passes included.
pub(crate) fn pass_nr(ctx: &Context, viewport: ViewportId) -> u64 {
    pass_nr_beside(ctx, frame::running(ctx), viewport)
}

/// The pass number of `viewport` while `running` is the running pass: for a sweep over the records of every viewport,
/// which reads the running pass once.
pub(crate) fn pass_nr_beside(ctx: &Context, running: Option<frame::PassFacts>, viewport: ViewportId) -> u64 {
    match running {
        Some(facts) if facts.viewport == viewport => facts.pass_nr,
        _ => ctx.cumulative_pass_nr_for(viewport),
    }
}

/// The frame number of `viewport`.
pub(crate) fn frame_nr(ctx: &Context, viewport: ViewportId) -> u64 {
    match frame::running(ctx) {
        Some(facts) if facts.viewport == viewport => facts.frame_nr,
        _ => ctx.cumulative_frame_nr_for(viewport),
    }
}

/// The root viewport's frame number: the key of every once-per-frame service, because child viewports'
/// passes run inside the root's frame.
pub(crate) fn root_frame_nr(ctx: &Context) -> u64 {
    ctx.cumulative_frame_nr_for(ViewportId::ROOT)
}

/// The viewport whose pass is running.
#[doc(hidden)]
#[inline]
pub fn current_viewport(ctx: &Context) -> ViewportId {
    match frame::running(ctx) {
        Some(facts) => facts.viewport,
        None => ctx.viewport_id(),
    }
}

/// The running pass's window content, in its own points: the rect the pass lays out in.
pub(crate) fn content_rect(ctx: &Context) -> egui::Rect {
    ctx.content_rect()
}

/// The viewports egui reports for the running pass: the windows open when its frame began, so one that opens in the
/// frame joins the list in the next, and one that closes in it leaves it there.
pub(crate) fn live_viewports(ctx: &Context) -> Vec<ViewportId> {
    ctx.input(|input| input.raw.viewports.keys().copied().collect())
}

/// Whether the running pass is the first of its frame: not one that repeats a discarded pass.
pub(crate) fn first_of_frame(ctx: &Context) -> bool {
    ctx.current_pass_index() == 0
}

/// Registers on `ctx`, once, what drops a viewport's kept default root env ([`Env::forget_fallback`]) as each of its
/// passes starts, from the pass after this call on: for a context with no runtime, which has no begin hook.
pub(crate) fn forget_fallback_each_pass(ctx: &Context) {
    if ctx.plugin_opt::<ForgetFallback>().is_none() {
        ctx.add_plugin(ForgetFallback);
    }
}

/// The plugin of [`forget_fallback_each_pass`].
struct ForgetFallback;

impl Plugin for ForgetFallback {
    fn debug_name(&self) -> &'static str {
        "craft_ui.env_fallback"
    }

    // egui runs this for every pass, before anything shows in it, however the app runs its passes: its begin-pass
    // hooks skip `Context::begin_pass`.
    fn input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        Env::forget_fallback(ctx, input.viewport_id);
    }
}

/// The pass's time in seconds.
pub(crate) fn now(ctx: &Context) -> f64 {
    ctx.input(|input| input.time)
}
