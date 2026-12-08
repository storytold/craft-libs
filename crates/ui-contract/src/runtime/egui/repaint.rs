//! `request_repaint_after`, the one timed wake, and the immediate repaint request every other caller goes through.

use craft_host::Wake;
use egui::Context;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The wake of a job queue kept in its context's memory. The wake holds the context only while armed, so the queue
/// does not keep a context its app has dropped alive. The first call after arming takes the context and asks it for a
/// pass. The owner arms it before it submits a job, and in each pass before it takes the results while jobs are
/// queued or running; it disarms it when none are.
#[derive(Clone, Default)]
pub(crate) struct JobWake(Arc<Mutex<Option<Context>>>);

impl JobWake {
    /// The wake to give the queue: it calls [`Self::fire`].
    pub(crate) fn wake(&self) -> Wake {
        let this = self.clone();
        Wake::new(move || {
            #[cfg(feature = "testing")]
            if held(&this) {
                return;
            }
            this.fire();
        })
    }

    /// When armed, disarms and asks the context for a pass.
    pub(crate) fn fire(&self) {
        let ctx = lock(&self.0).take();
        if let Some(ctx) = ctx {
            request(&ctx);
        }
    }

    /// The next call of the wake asks `ctx` for a pass.
    pub(crate) fn arm(&self, ctx: &Context) {
        *lock(&self.0) = Some(ctx.clone());
    }

    /// Arms the wake while `busy`, and disarms it otherwise. Call it before taking the queue's results: a job that
    /// ends after the call wakes the context, and one that ended before it has its result taken in this pass.
    pub(crate) fn arm_while(&self, ctx: &Context, busy: impl FnOnce() -> bool) {
        self.arm(ctx);
        if !busy() {
            self.disarm();
        }
    }

    /// The wake asks for nothing until it is armed again.
    pub(crate) fn disarm(&self) {
        let ctx = lock(&self.0).take();
        drop(ctx);
    }
}

#[cfg(feature = "testing")]
thread_local! {
    /// The job-queue wakes [`hold_wakes`] holds back on this thread, in the order they were called.
    static HELD: std::cell::RefCell<Option<Vec<JobWake>>> = const { std::cell::RefCell::new(None) };
}

/// Holds back `wake`'s call when [`hold_wakes`] runs on this thread, and returns whether it did.
#[cfg(feature = "testing")]
fn held(wake: &JobWake) -> bool {
    HELD.with(|held| match &mut *held.borrow_mut() {
        Some(calls) => {
            calls.push(wake.clone());
            true
        }
        None => false,
    })
}

/// The job-queue wakes [`hold_wakes`] held back. [`HeldWakes::release`] calls them.
#[cfg(feature = "testing")]
#[doc(hidden)]
#[must_use]
pub struct HeldWakes(Vec<JobWake>);

#[cfg(feature = "testing")]
impl HeldWakes {
    /// Calls the held wakes in order.
    pub fn release(self) {
        for wake in self.0 {
            wake.fire();
        }
    }
}

/// Runs `f` and holds back the calls of the job-queue wakes that the jobs it finishes on this thread make, so a trial
/// can make them after the pass ends, as a lane thread does when it calls its wake late.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn hold_wakes<R>(f: impl FnOnce() -> R) -> (R, HeldWakes) {
    let mut holding = Holding(Some(HELD.with(|held| held.borrow_mut().replace(Vec::new()))));
    let out = f();
    (out, HeldWakes(holding.restore()))
}

/// Puts back the holding [`hold_wakes`] replaced, also when its closure panics; the wakes held until the panic are
/// called then.
#[cfg(feature = "testing")]
struct Holding(Option<Option<Vec<JobWake>>>);

#[cfg(feature = "testing")]
impl Holding {
    /// Puts the replaced holding back once and returns the wakes held since.
    fn restore(&mut self) -> Vec<JobWake> {
        match self.0.take() {
            Some(outer) => HELD.with(|held| std::mem::replace(&mut *held.borrow_mut(), outer)).unwrap_or_default(),
            None => Vec::new(),
        }
    }
}

#[cfg(feature = "testing")]
impl Drop for Holding {
    fn drop(&mut self) {
        for wake in self.restore() {
            wake.fire();
        }
    }
}

fn lock(armed: &Mutex<Option<Context>>) -> MutexGuard<'_, Option<Context>> {
    armed.lock().unwrap_or_else(PoisonError::into_inner)
}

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

/// Asks for one pass of `viewport` after `seconds`; the earliest request of a frame wins.
pub(crate) fn request_after(ctx: &Context, viewport: egui::ViewportId, seconds: f64) {
    crate::runtime::replay::note_wake_in(ctx, seconds);
    ctx.request_repaint_after_for(std::time::Duration::from_secs_f64(seconds.max(0.0)), viewport);
}

/// The animation time that makes egui's own animations jump; zero turns motion off.
pub(crate) fn animation_time(ctx: &Context) -> f32 {
    ctx.global_style().animation_time
}
