//! The state the pipeline touches on every run, held by the thread that runs a pass of its context.
//!
//! Between passes a context's `PassState` sits in its context data. The begin hook of a context's outermost pass on
//! a thread moves it into this thread; the end hook of that pass moves it back. Inside a pass a service in it is a
//! `RefCell` borrow of a plain field: no lookup in context data, no handle and no lock. A read made outside every
//! pass of the context (an input hook, a test between frames) moves the state into the thread for that read alone.
//!
//! A pass a panic left open leaves the state with its thread: later reads and passes of that context on the thread
//! find it there, and the begin hook of any pass on the thread moves it back to its context once no pass of that
//! context runs. Another thread can't reach the state while a pass holds it: the runtime touches these services only
//! from the thread that runs the pass.

use crate::runtime::egui::memory::{FastMap, Service};
use crate::runtime::frame::{PassFacts, PerViewport, Stamped, Stored};
use egui::{Context, IdSet};
use std::any::{Any, TypeId};
use std::cell::{Cell, RefCell};
use std::sync::Arc;

/// Identity of one context's pass state, without a reference back to egui's context.
#[derive(Clone, Default)]
pub(crate) struct ContextOwner(Arc<()>);

/// A service the pipeline touches on every run: a field of [`PassState`].
pub(crate) trait PassLocal: Sized + 'static {
    fn cell(state: &PassState) -> &RefCell<Self>;
}

macro_rules! pass_state {
    (
        services { $($(#[$service_attr:meta])* $service:ident: $service_ty:ty,)* }
        records { $($record:ident: $record_ty:ty,)* }
        stamped { $($stamped:ident: $stamped_ty:ty,)* }
    ) => {
        /// The pass-local services of one context, one cell each, so two of them may be borrowed at once.
        #[derive(Default)]
        pub(crate) struct PassState {
            owner: ContextOwner,
            $($(#[$service_attr])* $service: RefCell<$service_ty>,)*
            $($record: RefCell<PerViewport<$record_ty>>,)*
            $($stamped: RefCell<PerViewport<Stamped<$stamped_ty>>>,)*
            /// The per-viewport records of the types with no field here (generic ones, and those of crates above the
            /// runtime), by type: each value is a `RefCell<PerViewport<_>>`.
            others: RefCell<FastMap<TypeId, Box<dyn Any + Send>>>,
        }

        $($(#[$service_attr])* impl PassLocal for $service_ty {
            fn cell(state: &PassState) -> &RefCell<Self> {
                &state.$service
            }
        })*

        $(
            impl PassLocal for PerViewport<$record_ty> {
                fn cell(state: &PassState) -> &RefCell<Self> {
                    &state.$record
                }
            }

            impl Stored for $record_ty {
                fn records<R>(ctx: &Context, f: impl FnOnce(&mut PerViewport<Self>) -> R) -> R {
                    with(ctx, f)
                }
            }
        )*

        $(
            impl PassLocal for PerViewport<Stamped<$stamped_ty>> {
                fn cell(state: &PassState) -> &RefCell<Self> {
                    &state.$stamped
                }
            }

            impl Stored for $stamped_ty {
                fn stamped<R>(ctx: &Context, f: impl FnOnce(&mut PerViewport<Stamped<Self>>) -> R) -> R {
                    with(ctx, f)
                }
            }
        )*
    };
}

pass_state! {
    services {
        frame: crate::runtime::frame::FrameState,
        measuring: crate::runtime::measure::Measuring,
        registry: crate::runtime::memory::Registry,
        closes: crate::runtime::overlay::Closes,
        running_popups: crate::runtime::overlay::RunningPopups,
        scopes: crate::runtime::access::scope::Stack,
        root_tokens: crate::runtime::env::tokens::RootTokenCache,
        styles: crate::style::cache::StyleCache,
        style_groups: crate::style::cx::GroupCache,
        #[cfg(feature = "testing")]
        elisions: crate::runtime::egui::painted::Elisions,
        tooltip_grace: crate::contract::tooltip::Grace,
        presses: crate::runtime::pointer::PressCount,
        gestures: crate::runtime::edit::Gestures,
        reveals: crate::contract::steps::scroll_owner::Reveals,
        scroll_moves: crate::contract::steps::scroll_owner::ScrollMoves,
        editor_records: crate::contract::steps::report::EditorRecords,
        jumps: crate::contract::body::scroll::Jumps,
        shrink_reports: crate::layout::body::ShrinkReports,
        least_reports: crate::layout::body::LeastReports,
        fill_leasts: crate::layout::body::FillLeasts,
        row_shortfalls: crate::layout::body::RowShortfalls,
        surface_frames: crate::primitives::SurfaceFrames,
        surface_limits: crate::primitives::SurfaceLimits,
        held_over: crate::primitives::sensing::HeldOver,
        fill_counts: crate::layout::body::FillCounts,
        stack_ranks: crate::layout::body::StackRanks,
        content_fills: crate::layout::body::ContentFills,
        view_fills: crate::layout::body::ViewFills,
        view_content_fills: crate::layout::body::ViewContentFills,
        view_children: crate::layout::body::ViewChildren,
        held_widths: crate::layout::body::HeldWidths,
        held_cells: crate::layout::body::HeldCells,
        line_breaks: crate::layout::body::LineBreaks,
        counted_rows: crate::layout::body::CountedRows,
        cut_labels: crate::layout::body::CutLabels,
        rows_extents: crate::layout::body::RowsExtents,
        first_lines: crate::layout::body::FirstLines,
        row_lines: crate::layout::body::RowLines,
        wrap_rows: crate::layout::body::WrapRows,
        flow_starts: crate::layout::body::FlowStarts,
        brackets: crate::layout::body::Brackets,
        asked_widths: crate::layout::body::AskedWidths,
        cursors: crate::layout::body::Cursors,
        footer_slots: crate::contract::footer_slot::Slots,
        column_groups: crate::layout::column_group::Open,
        section_groups: crate::layout::section_group::Open,
        popups: crate::contract::overlay::popups::Popups,
        access_reported: crate::runtime::egui::access::Reported,
        windows: crate::runtime::windows::Shared,
        edit_cancels: crate::runtime::edit::CancelAll,
        drag_board: crate::runtime::drag::Board,
        commands: crate::runtime::commands::board::Board,
        inspect: crate::runtime::inspect::Log,
        recorder: crate::runtime::replay::Recorder,
        pen: crate::runtime::pen::InstalledPen,
        links: crate::runtime::egui::output::InstalledLinks,
        clipboard: crate::runtime::egui::clipboard::Installed,
        text_fields: crate::runtime::egui::text_fields::Fields,
        #[cfg(feature = "testing")]
        noted: crate::runtime::egui::widgets::noted::Noted,
        #[cfg(feature = "testing")]
        style_record: crate::testing::style::StyleRecord,
        #[cfg(feature = "testing")]
        type_runs: crate::runtime::measure::TypeRuns,
        #[cfg(feature = "testing")]
        memo_log: crate::runtime::measure::MemoLog,
        #[cfg(feature = "testing")]
        pass_totals: crate::runtime::measure::PassTotals,
        #[cfg(feature = "testing")]
        derived_builds: crate::runtime::measure::DerivedBuilds,
    }
    records {
        focus: crate::runtime::focus::State,
        wheel: crate::runtime::wheel::State,
        cursor: crate::runtime::cursor::State,
        layout: crate::runtime::layout_memory::Entries,
        lazy: crate::runtime::lazy::Store,
        derived: crate::runtime::derived::Store,
        arenas: crate::primitives::sensing::Arenas,
        envs: crate::runtime::env::ViewportEnvs,
        pointer: crate::runtime::pointer::Memory,
        shapes: crate::runtime::pointer::Shapes,
        overlay_persist: crate::runtime::overlay::Persist,
        announced: crate::runtime::access::live::Announced,
        motion: crate::runtime::motion::Wanted,
        drop_targets: crate::runtime::drag::Targets,
        keys: crate::runtime::keys::Stage,
        window_records: crate::runtime::windows::Record,
        raw_input: crate::runtime::egui::input::RawState,
    }
    stamped {
        kept_measures: crate::contract::KeptMeasures,
        reads: crate::runtime::reads::Reads,
        read_runs: crate::runtime::reads::Runs,
        ids: crate::contract::steps::id::IdPass,
        pass_pointer: Arc<crate::runtime::pointer::PassPointer>,
        overlay_pass: crate::runtime::overlay::Pass,
        shown_ids: IdSet,
        edge_step_taken: crate::contract::reorder::EdgeStepTaken,
    }
}

/// A context's pass state while a thread holds it.
struct Held {
    ctx: Context,
    state: Box<PassState>,
    /// The innermost pass is read throughout the component pipeline.
    pass: Cell<Option<PassFacts>>,
    /// The passes waiting for nested viewports, innermost last. A pass a panic unwound through
    /// stays until a pass of its viewport begins again.
    outer_passes: RefCell<Vec<PassFacts>>,
}

impl Held {
    fn running(&self) -> bool {
        self.pass.get().is_some()
    }
}

struct HeldStates {
    entries: Vec<Held>,
    current: Cell<usize>,
}

impl HeldStates {
    fn take(&mut self, ctx: &Context) -> Option<Held> {
        self.get(ctx)?;
        Some(self.entries.swap_remove(self.current.get()))
    }

    /// Service reads in the same context reuse its slot. A nested context or a swap on release
    /// can change the slot, so verify its owner before reusing it.
    fn get(&self, ctx: &Context) -> Option<&Held> {
        if let Some(entry) = self.entries.get(self.current.get()).filter(|entry| entry.ctx == *ctx) {
            return Some(entry);
        }
        let at = self.entries.iter().position(|entry| entry.ctx == *ctx)?;
        self.current.set(at);
        Some(&self.entries[at])
    }
}

thread_local! {
    /// The pass states this thread holds: one per context with a pass running here, and one a panic left behind.
    static HELD: RefCell<HeldStates> = const { RefCell::new(HeldStates { entries: Vec::new(), current: Cell::new(0) }) };
}

scoped_tls::scoped_thread_local!(static RUNNING: Held);

/// Descendants use the binding of their outer component. A nested, different context
/// continues to find its own state among the thread's other held contexts.
pub(crate) fn in_component_tree() -> bool {
    RUNNING.is_set()
}

fn bound(ctx: &Context) -> bool {
    RUNNING.is_set() && RUNNING.with(|entry| entry.ctx == *ctx)
}

/// Gives an environment its context's identity, not ownership of the context.
pub(crate) fn context_owner(ctx: &Context) -> ContextOwner {
    with_state(ctx, |state| state.owner.clone())
}

/// Routes a detached environment's read to its context on this thread, if held here. An unrelated nested context
/// is never a substitute. The caller only records the read; it must not start or end a pass here.
pub(crate) fn with_held_context(owner: &ContextOwner, read: impl FnOnce(&Context)) {
    let ours = |entry: &Held| Arc::ptr_eq(&owner.0, &entry.state.owner.0);
    if RUNNING.is_set() && RUNNING.with(ours) {
        RUNNING.with(|entry| read(&entry.ctx));
    } else {
        HELD.with(|held| {
            if let Some(entry) = held.borrow().entries.iter().find(|entry| ours(entry)) {
                read(&entry.ctx);
            }
        });
    }
}

/// Whether a pass of `ctx` runs on this thread: only such a thread may touch the context's pass state. A control
/// server or agent link thread never may.
pub(crate) fn in_pass_here(ctx: &Context) -> bool {
    running(ctx).is_some()
}

pub(crate) fn with_component_tree<R>(ctx: &Context, run: impl FnOnce() -> R) -> R {
    let entry = HELD.with(|held| held.try_borrow_mut().ok().map(|mut held| held.take(ctx)));
    let entry = match entry {
        Some(Some(entry)) => Some(entry),
        // No pass of `ctx` holds its state on this thread: components shown in an egui UI the runtime plugin does not
        // hook (an app that shows craft components in its own egui code). Hold the state for the whole tree, as a
        // begin hook holds it for the pass, so the tree's reads come from the binding instead of each moving the state
        // out of the context's data and back (`visit`). The guard below parks it again, as the end hook would.
        Some(None) => {
            hold(ctx);
            HELD.with(|held| held.borrow_mut().take(ctx))
        }
        None => None,
    };
    let Some(entry) = entry else { return run() };

    // The binding unwinds before this guard, so a panic also returns the state to its owner.
    struct Restore(Option<Held>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(entry) = self.0.take() {
                if entry.running() {
                    keep(entry);
                } else {
                    park(entry);
                }
            }
        }
    }
    let restore = Restore(Some(entry));
    match &restore.0 {
        Some(entry) => RUNNING.set(entry, run),
        None => run(),
    }
}

/// Runs `run` inside a component tree, as a component's run does: a memoized view or a `Lazy` child shown outside
/// every component reads its services from the binding instead of looking up the thread's held states on every read.
pub(crate) fn in_tree<R>(ctx: &Context, run: impl FnOnce() -> R) -> R {
    if in_component_tree() { run() } else { with_component_tree(ctx, run) }
}

fn keep(entry: Held) {
    HELD.with(|held| {
        let mut held = held.borrow_mut();
        held.current.set(held.entries.len());
        held.entries.push(entry);
    });
}

/// The state of a context between passes; `None` while a thread holds it.
struct Parked(Option<Box<PassState>>);

impl Default for Parked {
    fn default() -> Self {
        Parked(Some(Box::default()))
    }
}

/// Runs `f` on the context's pass-local service of type `S`.
pub(crate) fn with<S: PassLocal, R>(ctx: &Context, f: impl FnOnce(&mut S) -> R) -> R {
    #[cfg(feature = "testing")]
    crate::runtime::layout_memory::guard::touch::<S>();
    with_state(ctx, |state| f(&mut S::cell(state).borrow_mut()))
}

/// Runs `f` on the context's records of `T`, one per viewport, for a type with no field in [`PassState`]. `f` makes
/// no call that reaches the context, so no other record of this kind is first used inside it.
pub(crate) fn with_records<T: Stored, R>(ctx: &Context, f: impl FnOnce(&mut PerViewport<T>) -> R) -> R {
    with_state(ctx, |state| {
        let key = TypeId::of::<PerViewport<T>>();
        if !state.others.borrow().contains_key(&key) {
            state.others.borrow_mut().insert(key, Box::new(RefCell::new(PerViewport::<T>::default())));
        }
        let others = state.others.borrow();
        #[expect(clippy::expect_used, reason = "the entry under a type's id is created above with that type")]
        let records = others.get(&key).and_then(|records| records.downcast_ref::<RefCell<PerViewport<T>>>()).expect("the records of the type");
        f(&mut records.borrow_mut())
    })
}

/// The facts of the innermost running pass of `ctx` on this thread, `None` outside every pass of it.
#[inline]
pub(crate) fn running(ctx: &Context) -> Option<PassFacts> {
    if RUNNING.is_set()
        && let Some(facts) = RUNNING.with(|entry| (entry.ctx == *ctx).then(|| entry.pass.get()))
    {
        return facts;
    }
    unbound_running(ctx)
}

fn unbound_running(ctx: &Context) -> Option<PassFacts> {
    note_unbound();
    HELD.with(|held| held.borrow().get(ctx).and_then(|entry| entry.pass.get()))
}

/// The passes running on this thread for `ctx`, including suspended parent viewport passes.
pub(crate) fn active_passes(ctx: &Context) -> smallvec::SmallVec<[PassFacts; 2]> {
    with_entry(ctx, |entry| entry.outer_passes.borrow().iter().copied().chain(entry.pass.get()).collect()).unwrap_or_default()
}

/// Whether a pass of `viewport` is on the running stack of `ctx` under the innermost one: an outer pass waiting for
/// the immediate child viewport it opened.
pub(crate) fn outer_running(ctx: &Context, viewport: egui::ViewportId) -> bool {
    let outer = |entry: &Held| entry.outer_passes.borrow().iter().any(|pass| pass.viewport == viewport);
    if RUNNING.is_set()
        && let Some(found) = RUNNING.with(|entry| (entry.ctx == *ctx).then(|| outer(entry)))
    {
        return found;
    }
    HELD.with(|held| held.borrow().get(ctx).is_some_and(outer))
}

/// Puts the pass the begin hook starts on the running stack of `ctx`, whose state this thread holds: a pass of the
/// same viewport still there never ended (a panic unwound through it).
pub(crate) fn begin_running(ctx: &Context, facts: PassFacts) {
    let held = with_entry(ctx, |entry| {
        let mut passes = entry.outer_passes.borrow_mut();
        passes.retain(|pass| pass.viewport != facts.viewport);
        if let Some(previous) = entry.pass.replace(Some(facts)).filter(|pass| pass.viewport != facts.viewport) {
            passes.push(previous);
        }
    });
    debug_assert!(held.is_some(), "the begin hook holds the context's pass state");
}

/// Takes the innermost pass of `ctx` off its running stack: the end hook.
pub(crate) fn end_running(ctx: &Context) {
    with_entry(ctx, |entry| entry.pass.set(entry.outer_passes.borrow_mut().pop()));
}

/// Runs `f` on the entry of `ctx` this thread holds, bound or not.
fn with_entry<R>(ctx: &Context, f: impl FnOnce(&Held) -> R) -> Option<R> {
    if bound(ctx) {
        return Some(RUNNING.with(f));
    }
    HELD.with(|held| held.borrow().get(ctx).map(f))
}

/// Runs `f` on the context's pass state: inside its component tree, straight from the binding.
fn with_state<R>(ctx: &Context, f: impl FnOnce(&PassState) -> R) -> R {
    let mut call = Some(f);
    let mut out = None;
    with_state_dyn(ctx, &mut |state| {
        if let Some(f) = call.take() {
            out = Some(f(state));
        }
    });
    out.unwrap_or_else(|| unvisited())
}

/// The panic of a `with_state` whose callback did not run. Every service call holds this path, so it is a call to one
/// function.
#[cold]
#[inline(never)]
#[expect(clippy::panic, reason = "with_state_dyn calls its callback once on the bound, held and parked paths")]
fn unvisited() -> ! {
    panic!("the pass state was not visited")
}

/// The body of `with_state` over a callback that is not generic, so it compiles once: calls `f` once on the context's
/// pass state, straight from the binding inside its component tree.
fn with_state_dyn(ctx: &Context, f: &mut dyn FnMut(&PassState)) {
    if RUNNING.is_set()
        && RUNNING.with(|entry| {
            let ours = entry.ctx == *ctx;
            if ours {
                f(&entry.state);
            }
            ours
        })
    {
        return;
    }
    note_unbound();
    visit(ctx, f);
}

#[cfg(feature = "testing")]
thread_local! {
    static UNBOUND: Cell<u64> = const { Cell::new(0) };
}

/// How many reads of a pass state this thread made outside the component tree that binds it.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn unbound_reads() -> u64 {
    UNBOUND.with(Cell::get)
}

#[cfg(feature = "testing")]
thread_local! {
    static ACQUIRED: Cell<u64> = const { Cell::new(0) };
}

/// How many times this thread took a pass state out of its context's data.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn acquisitions() -> u64 {
    ACQUIRED.with(Cell::get)
}

#[inline]
fn note_unbound() {
    #[cfg(feature = "testing")]
    UNBOUND.with(|reads| reads.set(reads.get() + 1));
}

/// The state of a context its component tree does not bind: the thread's held entry, else the parked state, held for
/// this read alone. Shared by every service and caller.
fn visit(ctx: &Context, f: &mut dyn FnMut(&PassState)) {
    let found = HELD.with(|held| {
        let held = held.borrow();
        let Some(entry) = held.get(ctx) else { return false };
        f(&entry.state);
        true
    });
    if !found {
        // Outside every pass of the context: hold the state for this read alone.
        struct Release<'a>(&'a Context);
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                release(self.0);
            }
        }
        hold(ctx);
        let _release = Release(ctx);
        HELD.with(|held| {
            let held = held.borrow();
            #[expect(clippy::expect_used, reason = "`hold` has just moved the context's state into this thread")]
            let entry = held.get(ctx).expect("the state was just taken");
            f(&entry.state)
        })
    }
}

/// Moves the context's state into this thread unless it holds it already: the begin hook. States of other contexts
/// with no pass running here (a pass a panic left open) go back to their contexts first.
pub(crate) fn hold(ctx: &Context) {
    if bound(ctx) {
        return;
    }
    let stale: Vec<Held> = HELD.with(|held| held.borrow_mut().entries.extract_if(.., |entry| entry.ctx != *ctx && !entry.running()).collect());
    for held in stale {
        park(held);
    }
    if HELD.with(|held| held.borrow().get(ctx).is_some()) {
        return;
    }
    let state = Service::<Parked>::run(ctx, |parked| parked.0.take());
    debug_assert!(state.is_some(), "another thread holds this context's pass state");
    #[cfg(feature = "testing")]
    ACQUIRED.with(|taken| taken.set(taken.get() + 1));
    let state = state.unwrap_or_default();
    keep(Held { ctx: ctx.clone(), state, pass: Cell::new(None), outer_passes: RefCell::new(Vec::new()) });
}

/// Moves the context's state back into its context data unless a pass of it still runs on this thread: the end hook.
pub(crate) fn release(ctx: &Context) {
    if bound(ctx) {
        return;
    }
    let idle = HELD.with(|held| {
        let mut held = held.borrow_mut();
        if held.get(ctx).is_some_and(Held::running) { None } else { held.take(ctx) }
    });
    if let Some(held) = idle {
        park(held);
    }
}

fn park(held: Held) {
    Service::<Parked>::run(&held.ctx, |parked| parked.0 = Some(held.state));
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod binding_tests {
    use super::{
        Parked, PassState, begin_running, bound, end_running, hold, in_component_tree, in_pass_here, outer_running, release, running,
        with_component_tree, with_state,
    };
    use crate::runtime::egui::memory::Service;
    use crate::runtime::frame::PassFacts;
    use crate::runtime::windows::WindowHost;
    use crate::testing::trial;
    use egui::{Context, ViewportId};

    fn address(ctx: &Context) -> *const PassState {
        with_state(ctx, std::ptr::from_ref)
    }

    #[trial]
    fn frame_facts_outside_a_pass_read_running_and_clock_once() {
        use super::unbound_reads;
        use crate::runtime::frame;
        use crate::testing::Frames;

        let mut frames = Frames::new();
        let fresh = frame::facts(&frames.ctx);
        assert_eq!(fresh.now, 0.0, "a viewport has no stored clock before its first pass");
        frames.advance(1.0);
        let mut last_clock = 0.0;
        frames.frame(vec![], |ui| last_clock = frame::clock(ui.ctx()));
        assert!(last_clock > fresh.now, "the pass records its clock");
        let ctx = &frames.ctx;
        let before = unbound_reads();
        let facts = frame::facts(ctx);
        assert_eq!(unbound_reads() - before, 2, "one read checks the running pass and one reads the stored clock");
        assert_eq!(facts.viewport, ctx.viewport_id());
        assert_eq!(facts.pass_nr, ctx.cumulative_pass_nr_for(facts.viewport));
        assert_eq!(facts.frame_nr, ctx.cumulative_frame_nr_for(facts.viewport));
        assert_eq!(facts.now, last_clock);
        assert_eq!(facts.elapsed, 0.0, "outside a pass there is no elapsed step");
    }

    #[trial]
    fn nested_passes_restore_the_outer_viewport_after_a_child_restarts() {
        let ctx = Context::default();
        let root = ViewportId::ROOT;
        let child = ViewportId::from_hash_of("child");
        let pass = |viewport, pass_nr| PassFacts { viewport, pass_nr, frame_nr: 1, now: 0.0, elapsed: 0.0 };
        hold(&ctx);
        begin_running(&ctx, pass(root, 1));
        with_component_tree(&ctx, || {
            begin_running(&ctx, pass(child, 2));
            begin_running(&ctx, pass(child, 3));
            assert_eq!(crate::runtime::egui::pass::current_viewport(&ctx), child);
            assert_eq!(running(&ctx).map(|facts| facts.pass_nr), Some(3));
            assert!(outer_running(&ctx, root));
            assert!(!outer_running(&ctx, child));
            end_running(&ctx);
            assert_eq!(crate::runtime::egui::pass::current_viewport(&ctx), root);
            assert_eq!(running(&ctx).map(|facts| facts.pass_nr), Some(1));
        });
        end_running(&ctx);
        release(&ctx);
        assert!(running(&ctx).is_none());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[trial]
    fn worker_repaints_leave_the_ui_threads_pass_state_owned_by_its_pass() {
        use crate::runtime::egui::memory::Service;
        use crate::runtime::egui::repaint;
        use crate::runtime::windows::WindowHost;
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        let wakes: [fn(&Context); 3] =
            [repaint::request, |ctx| repaint::request_of(ctx, ViewportId::ROOT), |ctx| WindowHost::of(ctx).repaint_in(ViewportId::ROOT, -1.0)];
        for wake in wakes {
            let ctx = Context::default();
            let calls = Arc::new(AtomicUsize::new(0));
            let observed = Arc::clone(&calls);
            ctx.set_request_repaint_callback(move |_| {
                observed.fetch_add(1, Ordering::Relaxed);
            });
            hold(&ctx);
            begin_running(&ctx, PassFacts { viewport: ViewportId::ROOT, pass_nr: 7, frame_nr: 7, now: 1.0, elapsed: 0.0 });
            let original = address(&ctx);
            let worker_ctx = ctx.clone();
            let result = std::thread::spawn(move || wake(&worker_ctx)).join();
            let remained_owned = Service::<super::Parked>::run(&ctx, |parked| parked.0.is_none());
            end_running(&ctx);
            release(&ctx);
            assert!(result.is_ok(), "a transport worker may wake an active UI pass");
            assert!(remained_owned, "a worker must not park a replacement for the UI thread's state");
            assert_eq!(address(&ctx), original, "the installed state survives the wake");
            assert!(calls.load(Ordering::Relaxed) > 0, "the native event loop is still woken");
        }
    }
    #[trial]
    fn component_tree_restores_its_state_after_nested_context_access_and_unwind() {
        let outer = Context::default();
        let inner = Context::default();
        hold(&outer);
        begin_running(&outer, PassFacts { viewport: ViewportId::ROOT, pass_nr: 7, frame_nr: 7, now: 0.0, elapsed: 0.0 });
        let original = address(&outer);
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_component_tree(&outer, || {
                assert!(bound(&outer));
                assert!(!bound(&inner));
                assert_eq!(running(&outer).map(|facts| facts.pass_nr), Some(7), "the tree reads its pass from the binding");
                assert!(in_pass_here(&outer), "a hooked pass runs here");
                assert!(!in_pass_here(&inner), "a nested context has no pass running");
                assert!(running(&inner).is_none(), "a nested context has no pass running");
                assert_ne!(address(&inner), original);
                assert_eq!(address(&outer), original);
                std::panic::resume_unwind(Box::new("component unwound"));
            });
        }));
        assert!(unwound.is_err_and(|reason| reason.downcast_ref::<&str>() == Some(&"component unwound")));
        assert!(!in_component_tree());
        assert_eq!(address(&outer), original);
        assert_eq!(running(&outer).map(|facts| facts.pass_nr), Some(7), "the running pass outlives the unwound tree");
        end_running(&outer);
        release(&outer);
        assert!(running(&outer).is_none());
    }

    /// A component tree of a context no pass holds on this thread (an egui UI the runtime plugin does not hook) binds
    /// the context's own state for the tree, starts no pass, and parks the state again after it, also when it unwinds.
    #[trial]
    fn an_unhooked_component_tree_binds_the_state_for_the_tree_and_parks_it_after() {
        let ctx = Context::default();
        let parked = address(&ctx);
        for unwinds in [false, true] {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                with_component_tree(&ctx, || {
                    assert!(bound(&ctx), "the tree binds the state");
                    assert!(running(&ctx).is_none(), "binding the state starts no pass");
                    assert!(!in_pass_here(&ctx), "binding the state is no pass here");
                    assert_eq!(address(&ctx), parked, "the tree reads the context's own state");
                    if unwinds {
                        std::panic::resume_unwind(Box::new("component unwound"));
                    }
                });
            }));
            assert_eq!(result.is_err(), unwinds);
            assert!(!in_component_tree());
            assert!(Service::<Parked>::run(&ctx, |parked| parked.0.is_some()), "the state is parked again");
            assert_eq!(address(&ctx), parked, "the same state");
        }
    }

    /// A timed wake from a thread that runs no pass of the context (the control server's `WindowHost::repaint_in`, as
    /// an app starts) leaves the context's state with the pass that holds it: the runtime's records live in the pass
    /// state, so only the pass's thread may touch them.
    #[trial]
    fn a_record_first_used_off_the_pass_thread_leaves_the_state_with_the_pass() {
        let ctx = Context::default();
        hold(&ctx);
        let held = address(&ctx);
        let other = ctx.clone();
        let woke = std::thread::spawn(move || WindowHost::of(&other).repaint_in(ViewportId::ROOT, 0.5)).join();
        assert!(woke.is_ok(), "the other thread's wake returns");
        assert!(Service::<Parked>::run(&ctx, |parked| parked.0.is_none()), "nothing went back to the context meanwhile");
        assert_eq!(address(&ctx), held, "the pass's thread still holds its state");
        release(&ctx);
    }
}
