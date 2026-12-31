//! `request_repaint_after`, the one timed wake, and the immediate repaint request every other caller goes through.

use craft_host::Wake;
use egui::Context;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The wake of a job queue kept in its context's memory. The wake holds the context only while armed, so the queue
/// does not keep a context its app has dropped alive. The first call after arming takes the context and asks it for a
/// pass. The owner arms it before it submits a job, and in each pass before it takes the results while jobs are
/// queued or running; it disarms it when none are. The queue calls the wake only for a job that delivers a result, so
/// each submitted job also carries a [`JobLive`], which calls the wake when a job that ran ends without one: it was
/// cancelled or it panicked. The handle of a job the queue drops unrun calls nothing: the owner whose call dropped the
/// job arms or disarms the wake again after that call.
#[derive(Clone, Default)]
pub(crate) struct JobWake(Arc<WakeState>);

#[derive(Default)]
struct WakeState {
    armed: Mutex<Armed>,
    /// The jobs whose [`JobLive`] has not been dropped yet.
    live: AtomicUsize,
}

#[derive(Default)]
struct Armed {
    ctx: Option<Context>,
    /// How many times the wake was armed, so that a caller can disarm its own arming only.
    times: u64,
}

impl JobWake {
    /// The wake to give the queue: it calls [`Self::fire`].
    pub(crate) fn wake(&self) -> Wake {
        let this = self.clone();
        Wake::new(move || this.call())
    }

    /// The handle a submitted job holds until it ends. Make it before the job is submitted, move it into the job, and
    /// mark it [`JobLive::started`] first thing when the job runs.
    pub(crate) fn job(&self) -> JobLive {
        self.0.live.fetch_add(1, Ordering::SeqCst);
        JobLive { wake: self.clone(), started: false }
    }

    /// A call of the wake: fires it, unless [`hold_wakes`] holds the call back on this thread.
    fn call(&self) {
        #[cfg(feature = "testing")]
        if held(self) {
            return;
        }
        self.fire();
    }

    /// When armed, disarms and asks the context for a pass.
    pub(crate) fn fire(&self) {
        let ctx = lock(&self.0.armed).ctx.take();
        if let Some(ctx) = ctx {
            request(&ctx);
        }
    }

    /// The next call of the wake asks `ctx` for a pass. Where another thread can call [`Self::arm_while`], make the
    /// job's handle ([`Self::job`]) before this call: that thread then sees the handle or leaves this arming alone.
    pub(crate) fn arm(&self, ctx: &Context) {
        self.arm_counted(ctx);
    }

    /// Arms the wake, and returns the count of this arming.
    fn arm_counted(&self, ctx: &Context) -> u64 {
        let ctx = ctx.clone();
        let mut armed = lock(&self.0.armed);
        let before = armed.ctx.replace(ctx);
        armed.times += 1;
        let times = armed.times;
        drop(armed);
        drop(before);
        times
    }

    /// Arms the wake while jobs have not ended, the ones another thread is about to queue included, and disarms it
    /// otherwise. Call it before taking the queue's results: a job that ends after the call wakes the context, and one
    /// that ended before it has its result taken in this pass. When every job has ended but `in_queue` (how many are
    /// queued or running) finds one that has not left the queue yet, no later call is sure to come, so the wake is
    /// disarmed and this pass asks for the next one, which looks again. An arming another thread makes meanwhile stays.
    pub(crate) fn arm_while(&self, ctx: &Context, in_queue: impl FnOnce() -> usize) {
        let own = self.arm_counted(ctx);
        if self.0.live.load(Ordering::SeqCst) > 0 {
            return;
        }
        let in_queue = in_queue();
        let disarmed = {
            let mut armed = lock(&self.0.armed);
            if armed.times == own { armed.ctx.take() } else { None }
        };
        drop(disarmed);
        if in_queue > 0 {
            request(ctx);
        }
    }

    /// The wake asks for nothing until it is armed again.
    pub(crate) fn disarm(&self) {
        let ctx = lock(&self.0.armed).ctx.take();
        drop(ctx);
    }
}

/// Held by a submitted job: dropped when the job ends, it counts the job out, and calls the wake when the job ran.
pub(crate) struct JobLive {
    wake: JobWake,
    started: bool,
}

impl JobLive {
    /// The job runs: its end calls the wake. The job drops the handle on its lane, outside the queue's lock.
    pub(crate) fn started(&mut self) {
        self.started = true;
    }
}

impl Drop for JobLive {
    fn drop(&mut self) {
        self.wake.0.live.fetch_sub(1, Ordering::SeqCst);
        if self.started {
            self.wake.call();
        }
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

/// Runs the cleanup of an idle queue's wake, then calls the wake. `meanwhile` runs while the cleanup counts the queue's
/// jobs, and gets a function that arms the wake for `ctx`.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn wake_after_cleanup(ctx: &Context, meanwhile: impl FnOnce(&dyn Fn())) {
    let wake = JobWake::default();
    wake.arm_while(ctx, || {
        meanwhile(&|| wake.arm(ctx));
        0
    });
    wake.fire();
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

fn lock(armed: &Mutex<Armed>) -> MutexGuard<'_, Armed> {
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

/// The wait `request_next_frame` asks for: the shortest wait egui takes as a timed request. eframe schedules it as
/// it does an immediate request, for the next frame.
pub const NEXT_FRAME: std::time::Duration = std::time::Duration::from_nanos(1);

/// Asks for the next pass of `viewport` and no more: an animation that is still running asks again in that pass. An
/// immediate request would also have egui run the pass after it, which a value that settles in the next pass leaves
/// unchanged.
pub(crate) fn request_next_frame(ctx: &Context, viewport: egui::ViewportId) {
    // A transport or worker may wake this context while its UI thread owns the pass state.
    if crate::runtime::frame::running(ctx).is_some() {
        crate::runtime::replay::note_unsettled(ctx);
    }
    ctx.request_repaint_after_for(NEXT_FRAME, viewport);
}

/// Asks for one pass of `viewport` after `seconds`; the earliest request of a frame wins. A wait that is already over
/// asks for the next frame only, as [`request_next_frame`] does.
pub(crate) fn request_after(ctx: &Context, viewport: egui::ViewportId, seconds: f64) {
    crate::runtime::replay::note_wake_in(ctx, seconds);
    ctx.request_repaint_after_for(std::time::Duration::from_secs_f64(seconds.max(0.0)).max(NEXT_FRAME), viewport);
}

/// The animation time that makes egui's own animations jump; zero turns motion off.
pub(crate) fn animation_time(ctx: &Context) -> f32 {
    ctx.global_style().animation_time
}
