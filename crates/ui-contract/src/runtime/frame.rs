//! The frame plugin: the per-pass and per-frame steps, with the inputs the app sets and the outputs it drains.

use crate::runtime::commands::{self, CommandInput, CommandSet as _, Fired};
use crate::runtime::egui::input::{self as raw_input, Arrived, HeldInput, RawInput};
use crate::runtime::egui::memory::{self as store, Service};
use crate::runtime::egui::{clipboard, pass, scale, style};
use crate::runtime::env::{AltCodeKeys, AltCodePages, Env, RootEnv, Scale, WheelSpeed, WindowKey};
use crate::runtime::pass_state;
use crate::runtime::{access, cursor, drag, focus, ime, keys, layout_memory, measure, memory, motion, overlay, pointer, toast, wheel, windows};
use craft_behavior::{DocKey, GestureId};
use craft_host::Host;
use craft_host::target::{Os, WindowChrome};
use craft_keymap::Mods;
use craft_theme::{AppSizes, Appearance, Contrast, HitSizes, Mode, ModeChoice, SUITE_DEFAULT, Size, TextSize, ThemeDef, builtins, resolve_sized};
use egui::{Context, Id, Ui, ViewportId};
use std::any::TypeId;
use std::collections::HashMap;
use std::sync::Arc;

/// What the app sets before each frame.
#[derive(Clone)]
#[non_exhaustive]
pub struct FrameInput {
    /// The app's root values.
    pub root: RootEnv,
    /// App-scope command state, the binding overrides and the gate, set from app state.
    pub commands: CommandInput,
    /// The app's `Host`, read through `EnvView::host`. The app keeps one `Arc<Host>` across frames and installs a
    /// new one only to switch the language or a service: the scope's words are built again for a new host, and a new
    /// language runs every memoized view again (the language is part of its place).
    pub host: Option<Arc<Host>>,
    /// The modifiers the app's own tablet or latched-key reader holds down beyond the window's input.
    pub latched: Mods,
    /// The window in which the app's own egui code shows a modal this frame (a dialog the app draws itself, not a
    /// framework layer). It blocks the app's other windows as a framework app-modal layer open in it does: their
    /// presses, keys, wheel, pinches, rotations, text and pastes go nowhere, a press there brings the modal's window
    /// forward, they refuse to close, and the modal's window takes the keyboard if one of them has it when the modal
    /// opens. A panel floated into a window of its own is one of them. `None` (the default) when the app shows no such
    /// modal; set every frame from the app's own state.
    pub app_modal: Option<ViewportId>,
    /// A modal dialog the system shows outside the app, such as a native file picker. Its input stays outside all
    /// app viewports. The window behind it still paints its controls as it normally does.
    pub external_modal: bool,
    /// Whether the window system's input reaches the OS windows the runtime hosts.
    pub window_input: WindowInput,
    /// The file extensions (lower case, without the dot) whose OS drops the host takes itself, before any component:
    /// a dropped file with one of them goes to [`FrameOutput::claimed_files`] instead of the drop targets, and while
    /// it hovers no target sees it. A file whose name the OS doesn't tell while it hovers still hovers the targets.
    pub claimed_extensions: Vec<&'static str>,
}

/// Whether the window system's input reaches the OS windows the runtime hosts beside the root (a panel floated into
/// its own window). eframe gives the host only the root's raw input (`App::raw_input_hook`), so the host applies its
/// policy to the root there and gives it here for the rest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum WindowInput {
    /// The window system's input reaches every hosted window.
    #[default]
    Live,
    /// An agent-driven session: every window's events, hovered files and dropped files are dropped before any stage
    /// reads them, the root's included (the host drops the root's in its raw-input hook), so only the runtime's
    /// injected input reaches a window. Its window facts (size, focus, close requests) stay.
    Dropped,
}

impl FrameInput {
    /// A frame with `root` and no host.
    pub fn new(root: RootEnv) -> Self {
        FrameInput {
            root,
            commands: CommandInput::new(),
            host: None,
            latched: Mods::NONE,
            app_modal: None,
            external_modal: false,
            window_input: WindowInput::Live,
            claimed_extensions: Vec::new(),
        }
    }

    /// Adds `extensions` to the file drops the host takes itself ([`FrameInput::claimed_extensions`]).
    pub fn claim_files(&mut self, extensions: &[&'static str]) {
        for extension in extensions {
            if !self.claimed_extensions.contains(extension) {
                self.claimed_extensions.push(extension);
            }
        }
    }

    /// Sets whether the window system's input reaches the hosted windows.
    pub fn window_input(mut self, window_input: WindowInput) -> Self {
        self.window_input = window_input;
        self
    }

    /// Sets the command input.
    pub fn commands(mut self, commands: CommandInput) -> Self {
        self.commands = commands;
        self
    }

    /// Sets the modifiers latched beyond the window's input.
    pub fn latched(mut self, mods: Mods) -> Self {
        self.latched = mods;
        self
    }

    /// Sets the window in which the app's own egui code shows a modal ([`FrameInput::app_modal`](Self::app_modal)).
    pub fn app_modal(mut self, viewport: Option<ViewportId>) -> Self {
        self.app_modal = viewport;
        self
    }

    /// Reports whether a native dialog outside the app is holding input this frame.
    pub fn external_modal(mut self, open: bool) -> Self {
        self.external_modal = open;
        self
    }

    /// Sets the host: the same `Arc<Host>` every frame, a new one to switch (see [`FrameInput::host`](Self::host)).
    pub fn host(mut self, host: Arc<Host>) -> Self {
        self.host = Some(host);
        self
    }
}

/// Which panels a window's chrome toggle hides (spec 1.8): the `window.toggle_panels` and
/// `window.toggle_panels_keep_tools` commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChromeToggle {
    /// Every panel of the window.
    Panels,
    /// Every panel of the window except the tools.
    PanelsKeepTools,
    /// Ends Tab and Shift+Tab hiding the panels; nothing when they are shown.
    ShowPanels,
    /// Reveals the edge while the window is body-only or its panels are hidden; `None` ends the reveal.
    Reveal(Option<super::env::RevealEdge>),
}

/// A step of the outer gesture of a container whose `ContainerProps::outer_edit` is on: one undo step over the edits of
/// its body's fields, from open to close. It carries no value; the fields' own events carry theirs, and a
/// `GestureHost` folds every gesture it handles while the outer one is open into it.
#[derive(Clone, Debug, PartialEq)]
pub enum OuterEdit {
    /// The container opened: the step begins, named by the container's label and document key.
    Begin {
        /// The outer gesture.
        id: GestureId,
        /// The resolved label of the container ("Image Size" for "Undo Image Size").
        label: Arc<str>,
        /// The container's document key.
        doc_key: Option<DocKey>,
    },
    /// The container closed as an OK: the edits since `Begin` stay, as one undo step.
    Commit {
        /// The outer gesture.
        id: GestureId,
    },
    /// The container closed any other way (Cancel, Escape, the close action, the app closing it): the edits since
    /// `Begin` are taken back.
    Cancel {
        /// The outer gesture.
        id: GestureId,
    },
}

/// What the runtime accumulated since the last `take_output`, across passes and discarded passes.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct FrameOutput {
    /// The app-scope commands fired since the last call, in order.
    pub fired: Vec<Fired>,
    /// The commands components took since the last call, in order, whatever fired them (a key, a menu row, the
    /// palette): what ran inside the framework, for an app that records the commands it runs (an action recorder).
    pub delivered: Vec<Fired>,
    /// The key presses since the last call that ran nothing because their chord binds only commands disabled where the
    /// press landed, in order: each as the key would have fired its first such command. The app says why it did not
    /// run (`commands::resolve`'s hint), as it does for a disabled menu row.
    pub dimmed: Vec<Fired>,
    /// The app-scope commands a key press fired while only the app's own command state disabled them, in order.
    /// Refusals by the gate or the modal rule are not listed.
    pub declined: Vec<Fired>,
    /// Text for the live announcement region.
    pub announcements: Vec<String>,
    /// The chrome toggles the windows asked for since the last call, in order: each names its viewport and whether the
    /// tools stay. The shells take their own toggles in the pass that records them; the host reads this list only to
    /// know that a toggle happened.
    pub chrome_toggles: Vec<(ViewportId, ChromeToggle)>,
    /// The gestures whose component was evicted while they ran. Every `GestureHost` reads the list with
    /// `handle_output` and ends the gestures it owns as a cancel with `CancelReason::Removed`.
    pub removed_gestures: Vec<GestureId>,
    /// The steps of outer gestures since the last call, in order. Every `GestureHost` reads them with `handle_output`,
    /// before `removed_gestures`.
    pub outer_edits: Vec<OuterEdit>,
    /// Whether a component refused this pass's input since the last call (`frame::refuse`): the app plays its alert.
    pub refused: bool,
    /// The components whose live preview ended because they stopped showing; the host ends the preview it holds for
    /// each id.
    pub ended_previews: Vec<egui::Id>,
    /// The open requests of the passes since the last call, in order (`open::request_open`), that nothing has run yet.
    /// `embed::before_input` runs each through `open::run` and hands the host this list empty, with the requests that
    /// failed in `open_failures`; a host that calls `take_output` itself runs each through `open::run`.
    pub opened: Vec<crate::runtime::open::OpenRequest>,
    /// The open failures since the last call, each with its request and the error: a `Reveal` worker's late ones,
    /// then, through `embed::before_input`, the requests `open::run` refused or could not start.
    pub open_failures: Vec<(crate::runtime::open::OpenRequest, String)>,
    /// The files dropped since the last call whose extension the host claimed ([`FrameInput::claimed_extensions`]),
    /// each with the window it was dropped on, in drop order. No drop target saw them.
    pub claimed_files: Vec<(ViewportId, crate::runtime::drag::OsFile)>,
}

/// The per-frame and per-context state of the frame loop.
#[derive(Default)]
pub(crate) struct FrameState {
    input: Option<FrameInput>,
    /// The root pass number when `set_input` was last called, so test drivers know whether a frame's input is set.
    input_pass: Option<u64>,
    /// The window of `FrameInput::app_modal` and the root frame its modal first showed in: its place in the modal stack
    /// (`overlay::modal_viewport`). It stays while the app names the same window frame after frame.
    app_modal: Option<(ViewportId, u64)>,
    /// The pointer tolerances of the app's resolved tokens (`tokens.size.hit`) and the `sizes` they came from:
    /// the input hook writes the slop before any `Env` exists, and the press lifecycle reads the hit target.
    hit: Option<(Arc<AppSizes>, HitSizes)>,
    output: FrameOutput,
    /// The shells the viewports' last passes showed, for aiming a chrome toggle at the window that holds focus.
    shells: Vec<ShellRecord>,
    /// The chrome toggles no shell has taken yet.
    toggles: Vec<PendingToggle>,
    /// Passes between their begin and end hooks: nested viewport passes count.
    passes_open: u32,
    /// How many frames began that ran nested in no other viewport's pass ([`outermost_frames`]).
    outermost_frames: u64,
    /// Whether the outermost open pass is a deferred viewport's ([`runs_outside_root`]).
    outside_root: bool,
    /// How many root-viewport passes the begin hook has run for: egui counts a pass when it ends.
    root_passes_hooked: u64,
    /// What other threads read of the passes ([`drawing`]), fetched by the first pass.
    drawing: Option<Service<Drawing>>,
    sweeps: HashMap<TypeId, fn(&Context)>,
    /// What a layer above the runtime reads at the begin hook, after the pointer snapshot and before any component runs.
    begins: HashMap<TypeId, fn(&Context)>,
    frame_layers: Option<fn(&Context)>,
    /// The zoom over the root window's native scale that the frame's input chose for its scale.
    zoom: Option<f32>,
}

/// A window shell as its latest pass left it.
struct ShellRecord {
    viewport: ViewportId,
    window: WindowKey,
    /// The shell's root container, an instance of its window command scope.
    root: Id,
    pass: u64,
}

/// A chrome toggle waiting for its window's shell.
#[derive(Clone)]
struct PendingToggle {
    viewport: ViewportId,
    /// The window that held focus when the toggle was asked for; none when no shell of the viewport did.
    window: Option<WindowKey>,
    toggle: ChromeToggle,
    pass: u64,
}

/// How many passes a shell has to take its toggle before the toggle is dropped.
const TOGGLE_PASSES: u64 = 2;

/// Records of one runtime service, one per viewport, kept from the viewport's first pass until it closes: the root's
/// begin hook drops the records of the viewports egui no longer reports as a frame begins.
#[doc(hidden)]
pub struct PerViewport<T> {
    /// One or two entries: a linear search beats hashing.
    records: Vec<(ViewportId, T)>,
    pruning: bool,
}

impl<T> Default for PerViewport<T> {
    fn default() -> Self {
        PerViewport { records: Vec::new(), pruning: false }
    }
}

/// How a record that follows the passes of its viewport advanced to the running pass.
#[doc(hidden)]
pub enum PassStep {
    /// The viewport's previous pass left this record.
    Next,
    /// A pass or more went by without touching it.
    Skipped,
}

/// A record that resets when its viewport's pass number changes.
#[derive(Default)]
#[doc(hidden)]
pub struct Stamped<T> {
    pass: u64,
    value: T,
}

impl<T> Stamped<T> {
    /// The record as its viewport's latest pass left it.
    pub(crate) fn value(&self) -> &T {
        &self.value
    }
}

impl<T: Default> PerViewport<T> {
    fn record(&mut self, viewport: ViewportId) -> &mut T {
        let at = match self.records.iter().position(|(id, _)| *id == viewport) {
            Some(at) => at,
            None => {
                self.records.push((viewport, T::default()));
                self.records.len() - 1
            }
        };
        &mut self.records[at].1
    }
}

/// Where the records of a [`PerViewport`] type live: in the context's pass state, a field of it for the types the
/// runtime names there (`runtime::pass_state`, which overrides these), else by type beside the fields.
#[doc(hidden)]
pub trait Stored: Default + Send + 'static {
    /// Runs `f` on the records of this type.
    fn records<R>(ctx: &Context, f: impl FnOnce(&mut PerViewport<Self>) -> R) -> R {
        pass_state::with_records::<Self, R>(ctx, f)
    }

    /// Runs `f` on the stamped records of this type.
    fn stamped<R>(ctx: &Context, f: impl FnOnce(&mut PerViewport<Stamped<Self>>) -> R) -> R {
        pass_state::with_records::<Stamped<Self>, R>(ctx, f)
    }

    /// Drops the record of `viewport` when this type's records carry the viewport's pass number ([`Stamped`]): egui
    /// counts the passes of that viewport from zero again, which the begin hook finds. Other records stay.
    fn forget_restarted(_ctx: &Context, _viewport: ViewportId) {}
}

impl<T: Stored> Stored for Stamped<T> {
    fn records<R>(ctx: &Context, f: impl FnOnce(&mut PerViewport<Self>) -> R) -> R {
        T::stamped(ctx, f)
    }

    fn forget_restarted(ctx: &Context, viewport: ViewportId) {
        Self::records(ctx, |records| records.records.retain(|(id, _)| *id != viewport));
    }
}

impl<T: Stored> PerViewport<T> {
    /// Runs `f` on the record of `viewport`, created on first use.
    #[doc(hidden)]
    pub fn with<R>(ctx: &Context, viewport: ViewportId, f: impl FnOnce(&mut T) -> R) -> R {
        let mut f = Some(f);
        let mut out = None;
        Self::visit(ctx, viewport, &mut |value| {
            if let Some(f) = f.take() {
                out = Some(f(value));
            }
        });
        #[expect(clippy::expect_used, reason = "visit calls its visitor once on the viewport's record")]
        out.expect("the viewport record was visited")
    }

    fn visit(ctx: &Context, viewport: ViewportId, f: &mut dyn FnMut(&mut T)) {
        // The prune registration runs outside the records' borrow: it reaches the context.
        let registered = T::records(ctx, |records| {
            let registered = std::mem::replace(&mut records.pruning, true);
            f(records.record(viewport));
            registered
        });
        if !registered {
            Self::register_prune(ctx);
        }
    }

    /// Runs `f` on the record of `viewport` when it has one; creates none.
    #[doc(hidden)]
    pub fn with_existing<R>(ctx: &Context, viewport: ViewportId, f: impl FnOnce(&mut T) -> R) -> Option<R> {
        T::records(ctx, |records| records.records.iter_mut().find(|(id, _)| *id == viewport).map(|(_, record)| f(record)))
    }

    /// Runs `f` on the record of every viewport that has one.
    pub(crate) fn each(ctx: &Context, mut f: impl FnMut(&mut T)) {
        Self::each_viewport(ctx, |_, record| f(record));
    }

    /// Runs `f` on every existing record with its viewport.
    pub(crate) fn each_viewport(ctx: &Context, mut f: impl FnMut(ViewportId, &mut T)) {
        T::records(ctx, |records| records.records.iter_mut().for_each(|(viewport, record)| f(*viewport, record)));
    }

    fn register_prune(ctx: &Context) {
        fn prune<T: Stored>(ctx: &Context, live: &[ViewportId]) {
            let closed = T::records(ctx, |records| records.records.extract_if(.., |(viewport, _)| !live.contains(viewport)).collect::<Vec<_>>());
            drop(closed);
        }
        register_prune(ctx, TypeId::of::<T>(), prune::<T>);
        store::with::<Prunes, _>(ctx, |prunes| {
            prunes.restarts.entry(TypeId::of::<T>()).or_insert(T::forget_restarted);
        });
    }
}

impl<T: Stored> PerViewport<Stamped<T>> {
    /// Runs `f` on the record of `viewport` for its pass `pass_nr`; `reset` runs first when the pass changed.
    #[doc(hidden)]
    pub fn with_pass<R>(ctx: &Context, viewport: ViewportId, pass_nr: u64, reset: impl FnOnce(&mut T, PassStep), f: impl FnOnce(&mut T) -> R) -> R {
        let mut reset = Some(reset);
        let mut f = Some(f);
        let mut out = None;
        Self::visit_pass(
            ctx,
            viewport,
            pass_nr,
            &mut |value, step| {
                if let Some(reset) = reset.take() {
                    reset(value, step);
                }
            },
            &mut |value| {
                if let Some(f) = f.take() {
                    out = Some(f(value));
                }
            },
        );
        #[expect(clippy::expect_used, reason = "visit_pass visits the current record exactly once")]
        out.expect("the stamped viewport record was visited")
    }

    // Callers share stamp validation and reset ordering, including the parked-record lookup.
    fn visit_pass(ctx: &Context, viewport: ViewportId, pass_nr: u64, reset: &mut dyn FnMut(&mut T, PassStep), f: &mut dyn FnMut(&mut T)) {
        Self::visit(ctx, viewport, &mut |record| {
            if record.pass != pass_nr {
                reset(&mut record.value, if record.pass + 1 == pass_nr { PassStep::Next } else { PassStep::Skipped });
                record.pass = pass_nr;
            }
            f(&mut record.value);
        });
    }
}

/// What drops the records of closed viewports as a frame begins, and the pass-stamped records of a viewport whose pass
/// count egui started again. Context data, not pass state: a record's first use registers its prunes, and that use may
/// come from a thread that runs no pass (the control server's wake).
#[derive(Default)]
struct Prunes {
    closed: HashMap<TypeId, fn(&Context, &[ViewportId])>,
    restarts: HashMap<TypeId, fn(&Context, ViewportId)>,
}

/// Registers the prune of a service's per-viewport records to the open viewports ([`prune_closed`]), once per service
/// type.
pub(crate) fn register_prune(ctx: &Context, key: TypeId, prune: fn(&Context, &[ViewportId])) {
    store::with::<Prunes, _>(ctx, |prunes| {
        prunes.closed.entry(key).or_insert(prune);
    });
}

/// Drops the records of the viewports that have closed, at the start of a frame. A pass's list of viewports dates from
/// the start of its frame, so only there does it name every viewport with a record that is still open: later in the
/// frame it lacks the ones the frame opened.
fn prune_closed(ctx: &Context) {
    let live = pass::live_viewports(ctx);
    let prunes: Vec<fn(&Context, &[ViewportId])> = store::with::<Prunes, _>(ctx, |prunes| prunes.closed.values().copied().collect());
    for prune in prunes {
        prune(ctx, &live);
    }
    drag::end_closed(ctx, &live);
}

/// Drops the pass-stamped records of `viewport`, whose passes egui counts from zero again.
fn forget_restarted(ctx: &Context, viewport: ViewportId) {
    let restarts: Vec<fn(&Context, ViewportId)> = store::with::<Prunes, _>(ctx, |prunes| prunes.restarts.values().copied().collect());
    for restart in restarts {
        restart(ctx, viewport);
    }
}

/// Registers a sweep the end hook runs for the running viewport's pass, once per service type.
pub(crate) fn register_end_sweep(ctx: &Context, key: TypeId, sweep: fn(&Context)) {
    pass_state::with::<FrameState, _>(ctx, |state| {
        state.sweeps.entry(key).or_insert(sweep);
    });
}

/// Registers a hook the begin hook runs for each viewport's pass after the pointer snapshot, once per service type:
/// a service of a layer above the runtime reads its state there before any component runs.
pub(crate) fn register_begin_hook(ctx: &Context, key: TypeId, hook: fn(&Context)) {
    pass_state::with::<FrameState, _>(ctx, |state| {
        state.begins.entry(key).or_insert(hook);
    });
}

/// Before the pass: from eframe's `App::raw_input_hook`, or before `run_ui` in tests. A call during a pass,
/// or after a pass whose plugin hooks did not run, is a debug assertion.
pub fn set_input(ctx: &Context, mut input: FrameInput) {
    // The scale the frame shows, read from the system once for the frame, and the zoom that shows it in the window
    // as last measured; `begin_pass` checks it against the window's scale of the pass itself.
    let (scale, zoom) = crate::runtime::env::system::interface_zoom(ctx, &input.root, ctx.native_pixels_per_point(), ctx.input(|i| i.time));
    input.root.scale = Scale(scale);
    let commands = input.commands.clone();
    let root_passes = pass::pass_nr(ctx, ViewportId::ROOT);
    let hooks_ran = pass_state::with::<FrameState, _>(ctx, |state| {
        debug_assert!(state.passes_open == 0, "set_input was called during a pass");
        let ran = state.root_passes_hooked == root_passes;
        if !state.hit.as_ref().is_some_and(|(sizes, _)| Arc::ptr_eq(sizes, &input.root.sizes)) {
            state.hit = Some((input.root.sizes.clone(), resolved_hit(&input.root.sizes)));
        }
        state.app_modal = match (input.app_modal, state.app_modal) {
            (Some(viewport), Some((shown, since))) if shown == viewport => Some((viewport, since)),
            (viewport, _) => viewport.map(|viewport| (viewport, pass::root_frame_nr(ctx))),
        };
        state.input = Some(input);
        state.input_pass = Some(root_passes);
        state.zoom = Some(zoom);
        ran
    });
    commands::set_input(ctx, &commands);
    clipboard::begin_frame(ctx);
    windows::set_input(ctx);
    debug_assert!(hooks_ran, "the runtime plugin's hooks did not run for the previous pass: drive frames with `Context::run_ui` or `run_pass`");
    scale::set_interface_scale(ctx, zoom);
}

/// Whether [`set_input`] has already run for the upcoming root pass.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn input_pending(ctx: &Context) -> bool {
    let root_passes = pass::pass_nr(ctx, ViewportId::ROOT);
    pass_state::with::<FrameState, _>(ctx, |state| state.input_pass == Some(root_passes))
}

/// The tokens the app's `sizes` give the default density: the built-in sets and the overrides apply in
/// `craft_theme`'s resolve, whichever theme carries them.
fn resolved_default(sizes: &AppSizes) -> craft_theme::Tokens {
    let appearance =
        Appearance { mode: Mode::Light, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
    resolve_sized(suite_default_theme(), appearance, None, sizes).tokens
}

/// The tolerances the app's `sizes` give the default density.
#[doc(hidden)]
pub fn resolved_hit(sizes: &AppSizes) -> HitSizes {
    resolved_default(sizes).size.hit
}

/// The standard icon size the default density gives (`size.icon.md`), for a context built without an env.
#[doc(hidden)]
pub fn resolved_icon_side(sizes: &AppSizes) -> f32 {
    resolved_default(sizes).size.icon.md
}

/// The built-in theme the tolerances resolve under.
fn suite_default_theme() -> &'static ThemeDef {
    let themes = builtins();
    themes.iter().find(|theme| theme.id.as_str() == SUITE_DEFAULT).unwrap_or(&themes[0])
}

/// The tolerances of the running frame: the app's, else the default density's.
fn frame_hit(ctx: &Context) -> HitSizes {
    pass_state::with::<FrameState, _>(ctx, |state| state.hit.as_ref().map(|(_, hit)| *hit)).unwrap_or_else(|| resolved_hit(&AppSizes::default()))
}

/// What the raw-input step reads of the frame's root values (`RootEnv`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct RootInput {
    pub(crate) wheel: WheelSpeed,
    pub(crate) alt_codes: AltCodePages,
    pub(crate) alt_code_keys: AltCodeKeys,
    pub(crate) ctrl_wheel_pinch: bool,
}

impl RootInput {
    fn of(root: &RootEnv) -> Self {
        RootInput { wheel: root.wheel, alt_codes: root.alt_codes, alt_code_keys: root.alt_code_keys, ctrl_wheel_pinch: root.ctrl_wheel_pinch }
    }
}

/// The raw-input values of the frame's root values; the defaults before the app sets any input.
pub(crate) fn root_input(ctx: &Context) -> RootInput {
    pass_state::with::<FrameState, _>(ctx, |state| state.input.as_ref().map(|input| RootInput::of(&input.root)))
        .unwrap_or_else(|| RootInput::of(&RootEnv::default()))
}

/// The modifiers the app latches beyond the window's input (`FrameInput::latched`).
pub(crate) fn latched(ctx: &Context) -> Mods {
    pass_state::with::<FrameState, _>(ctx, |state| state.input.as_ref().map_or(Mods::NONE, |input| input.latched))
}

/// The command repeat override for the viewport receiving this pass's shortcuts.
pub(crate) fn shortcut_repeat_ids(ctx: &Context, viewport: ViewportId) -> Option<Arc<[String]>> {
    pass_state::with::<FrameState, _>(ctx, |state| {
        let (target, ids) = state.input.as_ref()?.commands.shortcut_repeats.as_ref()?;
        (*target == viewport).then(|| Arc::clone(ids))
    })
}

/// The window in which the app's own egui code shows a modal this frame (`FrameInput::app_modal`), and the root frame
/// that modal first showed in.
pub(crate) fn app_modal(ctx: &Context) -> Option<(ViewportId, u64)> {
    pass_state::with::<FrameState, _>(ctx, |state| state.app_modal)
}

/// Whether a native dialog outside the app is holding input.
pub(crate) fn external_modal_open(ctx: &Context) -> bool {
    pass_state::with::<FrameState, _>(ctx, |state| state.input.as_ref().is_some_and(|input| input.external_modal))
}

/// The policy the running frame's `FrameInput` gave; `Live` outside a frame. A layer that reads window input of its
/// own (a native menu's clicks) drops it under `WindowInput::Dropped` as the runtime does.
pub fn window_input(ctx: &Context) -> WindowInput {
    pass_state::with::<FrameState, _>(ctx, |state| state.input.as_ref().map(|input| input.window_input)).unwrap_or_default()
}

/// How far a press may move and still be a click, in points: the app's hit tolerances (`HitSizes::slop`). egui's own
/// click options stay the app's.
pub(crate) fn slop(ctx: &Context) -> f32 {
    frame_hit(ctx).slop
}

/// Called by `install`: the passes the context ran before the plugin existed have no hooks to wait for.
pub(crate) fn seed_hooked_passes(ctx: &Context) {
    let root_passes = pass::pass_nr(ctx, ViewportId::ROOT);
    pass_state::with::<FrameState, _>(ctx, |state| state.root_passes_hooked = root_passes);
}

/// Whether a pass is between its begin and end hooks.
pub(crate) fn in_pass(ctx: &Context) -> bool {
    pass_state::with::<FrameState, _>(ctx, |state| state.passes_open > 0)
}

/// Whether the running pass is nested in none: every pass before it has put its commands out.
pub(crate) fn in_outermost_pass(ctx: &Context) -> bool {
    pass_state::with::<FrameState, _>(ctx, |state| state.passes_open == 1)
}

/// Whether the running pass is a deferred viewport's or nested in one, and so ends in no root pass.
pub(crate) fn runs_outside_root(ctx: &Context) -> bool {
    pass_state::with::<FrameState, _>(ctx, |state| state.passes_open > 0 && state.outside_root)
}

/// The passes as a thread that runs none of them sees them ([`WindowHost::drawing`](windows::WindowHost::drawing)).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Drawing {
    /// Whether the UI thread is inside a pass of any window.
    pub in_pass: bool,
    /// How many passes of the root window have ended.
    pub root_passes: u64,
}

/// The passes of `ctx` so far. Any thread may ask, also while a pass runs.
pub(crate) fn drawing(ctx: &Context) -> Drawing {
    Service::<Drawing>::run(ctx, |drawing| *drawing)
}

/// Tells the other threads that a pass of `viewport` began, or that it ended.
fn note_drawing(ctx: &Context, viewport: ViewportId, begins: bool) {
    let root_ends = !begins && viewport == ViewportId::ROOT;
    pass_state::with::<FrameState, _>(ctx, |state| {
        // The root's pass is nested in none, so its end also closes a child's pass that a caught panic left open.
        let in_pass = begins || !root_ends && state.passes_open > 0;
        state.drawing.get_or_insert_with(|| Service::of(ctx)).with(|drawing| {
            drawing.in_pass = in_pass;
            drawing.root_passes += u64::from(root_ends);
        });
    });
}

/// The count of the frames that ran nested in no other viewport's pass: the root's and those of deferred viewports. A
/// frame's passes share its number, as their commands reach the windows only after the last of them, and so do the passes
/// nested in it.
pub(crate) fn outermost_frames(ctx: &Context) -> u64 {
    pass_state::with::<FrameState, _>(ctx, |state| state.outermost_frames)
}

/// Records that the running pass refused its input (the text part refusing a Tab); the next `take_output` reports it
/// in `FrameOutput::refused`. Public so an app's own widget refuses through the same channel.
pub fn refuse(ctx: &Context) {
    pass_state::with::<FrameState, _>(ctx, |state| state.output.refused = true);
}

/// The extensions whose drops the host claimed for this frame ([`FrameInput::claimed_extensions`]).
pub(crate) fn claimed_extensions(ctx: &Context) -> Vec<&'static str> {
    pass_state::with::<FrameState, _>(ctx, |state| state.input.as_ref().map(|input| input.claimed_extensions.clone())).unwrap_or_default()
}

/// Adds files dropped on `viewport` that the host claimed to the next `FrameOutput`.
pub(crate) fn push_claimed(ctx: &Context, viewport: ViewportId, files: Vec<crate::runtime::drag::OsFile>) {
    pass_state::with::<FrameState, _>(ctx, |state| state.output.claimed_files.extend(files.into_iter().map(|file| (viewport, file))));
}

pub(crate) fn push_opened(ctx: &Context, request: crate::runtime::open::OpenRequest) {
    pass_state::with::<FrameState, _>(ctx, |state| state.output.opened.push(request));
}

#[derive(Default)]
struct OpenFailures(Vec<(crate::runtime::open::OpenRequest, String)>);

/// A reveal that failed on its own thread; the web reveals nothing, so only native code records one.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn push_open_failure(ctx: &Context, request: crate::runtime::open::OpenRequest, error: String) {
    crate::runtime::egui::memory::Service::<OpenFailures>::run(ctx, |failures| failures.0.push((request, error)));
}

#[cfg(feature = "testing")]
pub(crate) fn take_opened(ctx: &Context) -> Vec<crate::runtime::open::OpenRequest> {
    pass_state::with::<FrameState, _>(ctx, |state| std::mem::take(&mut state.output.opened))
}

/// Everything accumulated since the last call, across passes and discarded passes.
pub fn take_output(ctx: &Context) -> FrameOutput {
    let mut output = pass_state::with::<FrameState, _>(ctx, |state| std::mem::take(&mut state.output));
    output.open_failures.extend(crate::runtime::egui::memory::Service::<OpenFailures>::run(ctx, |failures| std::mem::take(&mut failures.0)));
    output.fired = commands::take_fired(ctx);
    output.delivered = commands::take_delivered(ctx);
    output.dimmed = commands::take_dimmed(ctx);
    output.declined = commands::take_declined(ctx);
    // The menu, palette and automation fires of the chrome and nav commands reach the app as ordinary fires with no
    // window: the focused window's shell takes a toggle, and its focus service a pane move, in the next pass. A key fire
    // already acted in the key stage. Quit, from any source, asks the root window to close through its close path.
    let focused = crate::runtime::egui::viewports::reported(ctx).into_iter().find(|(_, facts)| facts.focused).map(|(viewport, _)| viewport);
    for fired in &output.fired {
        if fired.phase == commands::FirePhase::Press && commands::QuitCommand::from_ref(&fired.command).is_some() {
            windows::act(ctx, ViewportId::ROOT, windows::WindowAction::Close);
        }
        // A host that reports no window's focus (one window, a test's frames) has its keys in the root: Ctrl+F6 still
        // moves there, to a tool window or, with none open, to the next pane.
        if fired.phase == commands::FirePhase::Press
            && let Some(command) = commands::ToolWindowCommand::from_ref(&fired.command)
        {
            let viewport = focused.unwrap_or_else(|| crate::runtime::egui::viewports::key_window(ctx));
            windows::cycle_tool_window(ctx, viewport, command == commands::ToolWindowCommand::NextToolWindow);
        }
        if fired.source == commands::FireSource::Key {
            continue;
        }
        if let (Some(command), Some(viewport)) = (commands::ChromeCommand::from_ref(&fired.command), focused) {
            queue_toggle(ctx, viewport, command.toggle());
        }
        if let (Some(command), Some(viewport)) = (commands::NavCommand::from_ref(&fired.command), focused) {
            keys::queue_nav(ctx, viewport, command);
        }
    }
    output
}

/// Sets the end hook's ghost-layer painter.
pub(crate) fn set_frame_layers(ctx: &Context, painter: Option<fn(&Context)>) {
    pass_state::with::<FrameState, _>(ctx, |state| state.frame_layers = painter);
}

/// Adds a gesture whose component was evicted to the next `FrameOutput`.
pub(crate) fn note_removed_gesture(ctx: &Context, id: GestureId) {
    pass_state::with::<FrameState, _>(ctx, |state| state.output.removed_gestures.push(id));
}

/// Adds a component whose live preview ended to the next `FrameOutput`.
pub(crate) fn note_ended_preview(ctx: &Context, id: Id) {
    pass_state::with::<FrameState, _>(ctx, |state| state.output.ended_previews.push(id));
}

/// Adds a step of an outer gesture to the next `FrameOutput`.
#[doc(hidden)]
pub fn note_outer_edit(ctx: &Context, edit: OuterEdit) {
    pass_state::with::<FrameState, _>(ctx, |state| state.output.outer_edits.push(edit));
}

/// Adds text to the next `FrameOutput`'s announcements.
pub(crate) fn announce(ctx: &Context, text: String) {
    pass_state::with::<FrameState, _>(ctx, |state| state.output.announcements.push(text));
}

/// Notes that something in the running pass is still waiting on background work, so any enclosing `MemoView`
/// reruns on the next pass without requesting a repaint itself.
#[doc(hidden)]
pub fn note_unsettled(ctx: &Context) {
    crate::runtime::replay::note_unsettled(ctx);
}

/// Asks for another pass of the viewport the running pass belongs to. Asked in a memoized view's run, that view runs in
/// the next pass, and so do the views around it, whose replay would hold its old run. Asked outside every view, every
/// view replays: app data a view shows reaches it through its props.
#[doc(hidden)]
pub fn request_repaint(ctx: &Context) {
    crate::runtime::replay::note_unsettled(ctx);
    raw_input::request_repaint_of(ctx, pass::current_viewport(ctx));
}

/// Asks for one more pass of the viewport the running pass belongs to after `seconds` (a playback clock, a poll);
/// the earliest request of a frame wins. A component asks through `Animate::wake_at`, which also needs no context.
pub fn request_repaint_after(ctx: &Context, seconds: f64) {
    crate::runtime::egui::repaint::request_after(ctx, crate::runtime::egui::pass::current_viewport(ctx), seconds);
}

/// The root window's scale this pass may carry another text size than when `set_input` chose the zoom (an X11 window
/// told of a new text size before the reader is): the zoom is set again, and the pass, laid out at the old one, is
/// drawn again at the new one before it shows.
fn rescale_to_window(ctx: &Context, now: f64) {
    let Some((root, chosen)) = pass_state::with::<FrameState, _>(ctx, |state| Some((state.input.as_ref()?.root.clone(), state.zoom?))) else {
        return;
    };
    let (scale, zoom) = crate::runtime::env::system::interface_zoom(ctx, &root, ctx.native_pixels_per_point(), now);
    // Compared with the zoom the input chose, not egui's: a host may set the zoom itself between frames.
    if zoom == chosen {
        return;
    }
    pass_state::with::<FrameState, _>(ctx, |state| {
        if let Some(input) = state.input.as_mut() {
            input.root.scale = Scale(scale);
        }
        state.zoom = Some(zoom);
    });
    scale::set_interface_scale(ctx, zoom);
    discard_pass(ctx, "interface scale");
}

/// Whether the running pass can still be discarded: egui runs a bounded number of passes a frame, and a discard asked
/// in the last one is ignored, so what that pass shows paints.
pub fn discardable(ctx: &Context) -> bool {
    crate::runtime::egui::sizing::discardable(ctx)
}

/// Whether egui will run the running pass again, so nothing of it paints: egui's `Context::will_discard`, or a discard
/// pass that layout memory asked for in this pass and requests from egui only at the pass's end. Host code that does
/// work once per shown frame (a frame count, a settle count) skips it while this is true; `will_discard` alone is still
/// false during the app's UI in a pass that a changed size runs again.
pub fn will_rerun(ctx: &Context) -> bool {
    ctx.will_discard() || crate::runtime::layout_memory::discard_pending(ctx)
}

/// Discards the running pass, so nothing of it paints, and runs it again, when [`discardable`]: for a host that learns
/// only after a part ran that the part showed what it must not. A pass after a discard carries no input (events,
/// injected steps and press edges enter a frame's first pass only); held state persists.
pub fn discard_pass(ctx: &Context, reason: &'static str) {
    crate::runtime::egui::sizing::request_discard(ctx, crate::runtime::egui::sizing::Rerun::App(reason));
}

/// Records the shell of window `window` in `viewport`, whose root container is `root`, so a chrome toggle finds the
/// window that holds focus.
#[doc(hidden)]
pub fn note_shell(ctx: &Context, viewport: ViewportId, window: &WindowKey, root: Id) {
    let pass = pass::pass_nr(ctx, viewport);
    pass_state::with::<FrameState, _>(ctx, |state| {
        state.shells.retain(|shell| shell.viewport != viewport || (shell.window != *window && shell.pass + TOGGLE_PASSES > pass));
        state.shells.push(ShellRecord { viewport, window: window.clone(), root, pass });
    });
}

/// The root container of the shell the latest pass of `viewport` showed: where a key pressed with nothing focused
/// matches, so the window's commands take it.
pub fn shell_root(ctx: &Context, viewport: ViewportId) -> Option<Id> {
    pass_state::with::<FrameState, _>(ctx, |state| {
        state.shells.iter().filter(|shell| shell.viewport == viewport).max_by_key(|shell| shell.pass).map(|shell| shell.root)
    })
}

/// Whether the shell of `window` that noted itself in `viewport` ([`note_shell`]) ran in the latest pass of `viewport`;
/// during a pass of it, also when it ran in the pass before. An embedded shell can go while its viewport stays open.
#[doc(hidden)]
pub fn shell_shows(ctx: &Context, viewport: ViewportId, window: &WindowKey) -> bool {
    let root = pass_state::with::<FrameState, _>(ctx, |state| {
        state.shells.iter().find(|shell| shell.viewport == viewport && shell.window == *window).map(|shell| shell.root)
    });
    root.is_some_and(|root| commands::instance_shows(ctx, root))
}

/// Adds a chrome toggle of `viewport` to the next `FrameOutput` and aims it at the window of the viewport that holds
/// focus, or at the first shell that asks when none does.
pub fn request_chrome_toggle(ctx: &Context, viewport: ViewportId, toggle: ChromeToggle) {
    queue_toggle(ctx, viewport, toggle);
    pass_state::with::<FrameState, _>(ctx, |state| state.output.chrome_toggles.push((viewport, toggle)));
}

fn queue_toggle(ctx: &Context, viewport: ViewportId, toggle: ChromeToggle) {
    let pass = pass::pass_nr(ctx, viewport);
    let candidates: Vec<(WindowKey, Id)> = pass_state::with::<FrameState, _>(ctx, |state| {
        state.shells.iter().filter(|shell| shell.viewport == viewport).map(|s| (s.window.clone(), s.root)).collect()
    });
    let window = candidates.into_iter().find(|(_, root)| commands::focus_within(ctx, *root)).map(|(window, _)| window);
    pass_state::with::<FrameState, _>(ctx, |state| {
        state.toggles.retain(|pending| pending.viewport != viewport || pending.pass + TOGGLE_PASSES > pass);
        state.toggles.push(PendingToggle { viewport, window, toggle, pass });
    });
}

/// Takes the chrome toggles of the window `window` in `viewport`: the ones aimed at it, and the ones no window held
/// focus for. A shell calls it once in each pass, so its window toggles in the pass the key went down.
#[doc(hidden)]
pub fn take_chrome_toggles(ctx: &Context, viewport: ViewportId, window: &WindowKey) -> Vec<ChromeToggle> {
    pass_state::with::<FrameState, _>(ctx, |state| {
        let wanted = |pending: &PendingToggle| pending.viewport == viewport && pending.window.as_ref().is_none_or(|aimed| aimed == window);
        measure::take_queued(ctx, &mut state.toggles, wanted).into_iter().map(|pending| pending.toggle).collect()
    })
}

/// The held input, the runtime's request to end the viewport's egui drag, the clock of its running pass and the theme of
/// its window.
#[derive(Default)]
struct ViewportRecord {
    held: HeldInput,
    press_cancelled: bool,
    /// `None` until the viewport's first pass begins.
    now: Option<f64>,
    /// The pass number of the viewport's latest pass the begin hook ran for.
    began: Option<u64>,
    window_theme: style::WindowTheme,
}

impl Stored for ViewportRecord {}

/// What a pass fixes for every step: its viewport, numbers and time.
#[derive(Clone, Copy)]
#[doc(hidden)]
pub struct PassFacts {
    pub viewport: ViewportId,
    pub pass_nr: u64,
    pub frame_nr: u64,
    /// The pass's time in seconds.
    pub now: f64,
    /// Seconds since this viewport's previous pass. A frame's later passes share its pass clock, so they read 0; a
    /// viewport's first pass reads 0.
    pub elapsed: f64,
}

/// The facts of the innermost running pass of `ctx` on this thread, `None` outside every pass of it. The begin hook
/// reads them; steps read them, none writes them.
#[doc(hidden)]
#[inline]
pub fn running(ctx: &Context) -> Option<PassFacts> {
    pass_state::running(ctx)
}

/// Seconds since this viewport's previous pass ([`PassFacts::elapsed`]): 0 in a frame's later passes, in a viewport's
/// first pass and outside every pass. For an app that steps its own animation by the pass clock.
pub fn pass_elapsed(ctx: &Context) -> f64 {
    facts(ctx).elapsed
}

/// The facts of the innermost running pass of `ctx`, or outside every pass of it, what the context says of its
/// current viewport.
pub(crate) fn facts(ctx: &Context) -> PassFacts {
    running(ctx).unwrap_or_else(|| {
        let viewport = ctx.viewport_id();
        PassFacts {
            viewport,
            pass_nr: ctx.cumulative_pass_nr_for(viewport),
            frame_nr: ctx.cumulative_frame_nr_for(viewport),
            now: last_clock(ctx, viewport),
            elapsed: 0.0,
        }
    })
}

/// The pass clock in seconds rounded down to a multiple of `step`, for content that changes with time (a rescan every
/// few seconds, a "5 minutes ago"): the running view is shown again at the next multiple. Between two steps a run
/// shows what the last one showed, so a memoized view that reads it replays until the next step and runs then. A
/// `step` of zero or less returns the clock and shows the view again in every pass.
pub fn stepped_clock(ctx: &Context, step: f64) -> f64 {
    let now = clock(ctx);
    if step <= 0.0 {
        crate::runtime::motion::note_unsettled(ctx);
        return now;
    }
    let at = (now / step).floor() * step;
    crate::runtime::motion::wake_at(ctx, at + step);
    at
}

/// The running pass's time in seconds, the same on every pass of a frame: for app code that times a wait. Content
/// that changes with time reads [`stepped_clock`], which shows it again when the value it read changes; this read
/// notes nothing, for timing events in the component that has the pointer or the focus.
pub fn clock(ctx: &Context) -> f64 {
    match running(ctx) {
        Some(facts) => facts.now,
        None => last_clock(ctx, ctx.viewport_id()),
    }
}

fn last_clock(ctx: &Context, viewport: ViewportId) -> f64 {
    PerViewport::<ViewportRecord>::with(ctx, viewport, |record| record.now.unwrap_or(0.0))
}

/// Records that the runtime cancelled the captured press of the running viewport; the next begin hook ends
/// egui's drag so hover reaches other widgets again.
pub(crate) fn note_cancelled_press(ctx: &Context) {
    note_cancelled_press_in(ctx, pass::current_viewport(ctx));
}

/// Records that the runtime cancelled the captured press of `viewport` and asks that viewport for a pass.
pub(crate) fn note_cancelled_press_in(ctx: &Context, viewport: ViewportId) {
    PerViewport::<ViewportRecord>::with(ctx, viewport, |record| record.press_cancelled = true);
    crate::runtime::egui::repaint::request_of(ctx, viewport);
}

/// Whether the one-press rule (H0) holds input of `viewport` for its next frame.
#[cfg(feature = "testing")]
pub(crate) fn holds_input(ctx: &Context, viewport: ViewportId) -> bool {
    PerViewport::<ViewportRecord>::with(ctx, viewport, |record| record.held.holds())
}

/// The events the one-press rule (H0) or the key stage held that the frame `frame` of `viewport` gets, read in its
/// input hook before H0 hands them on.
pub(crate) fn held_for(ctx: &Context, viewport: ViewportId, frame: u64) -> Vec<egui::Event> {
    PerViewport::<ViewportRecord>::with(ctx, viewport, |record| record.held.delivered_in(frame))
}

/// Whether tagged pointer records still own a flight, including on discard reruns and at pass end.
pub(crate) fn held_injected_pointer(ctx: &Context, viewport: ViewportId) -> bool {
    PerViewport::<ViewportRecord>::with(ctx, viewport, |record| record.held.has_injected_pointer())
}

pub(crate) fn discard_held_injected_step(ctx: &Context, viewport: ViewportId, step: crate::runtime::egui::injected::StepId) {
    PerViewport::<ViewportRecord>::with(ctx, viewport, |record| record.held.discard_injected_step(step));
}

/// Drops the reportless text-editing AccessKit requests `viewport` holds for its next frame whose target is the node of
/// `owner` or one of its text runs.
pub(crate) fn discard_held_text_edits(ctx: &Context, viewport: ViewportId, owner: egui::Id) {
    let key = crate::runtime::egui::access::node_key(owner);
    // The owner table is read outside the viewport record, which holds the context's data while it runs.
    let mut targets = Vec::new();
    PerViewport::<ViewportRecord>::with(ctx, viewport, |record| {
        record.held.discard_reportless_text_edits(|node| {
            targets.push(node);
            false
        });
    });
    targets.retain(|node| crate::runtime::access::text::owner_node(ctx, *node) == key);
    if !targets.is_empty() {
        PerViewport::<ViewportRecord>::with(ctx, viewport, |record| record.held.discard_reportless_text_edits(|node| targets.contains(&node)));
    }
}

pub(crate) fn held_reset_answers(ctx: &Context, viewport: ViewportId) -> Vec<egui::ImeResetId> {
    PerViewport::<ViewportRecord>::with(ctx, viewport, |record| record.held.reset_answers())
}

/// The current frame's root on `ctx`, the default one before the app gave a frame its input.
fn frame_root(ctx: &Context) -> RootEnv {
    let root = pass_state::with::<FrameState, _>(ctx, |state| state.input.as_ref().map(|input| input.root.clone()));
    root.unwrap_or_else(|| RootEnv::fallback(ctx))
}

/// Whether egui's own style follows the theme under `root`.
fn egui_follows_theme(root: &RootEnv) -> bool {
    root.values.get::<style::EguiStyle>() == style::EguiStyle::Theme
}

/// Whether the window is given no theme of its own under an egui style that follows the theme
/// (`style::set_theme_visuals`). Elsewhere it takes the mode the root resolved.
///
/// - On macOS, while the mode choice is `System`: a window with a theme of its own no longer reports the OS's mode.
/// - On Windows, while the theme also has both modes: the window's title bar then changes with the OS by itself. A theme
///   with one mode needs its own title bar, and a Windows window reports the OS's mode whatever its theme is.
/// - Never on Linux: the desktop's settings give the OS's mode there, and X11 shows a window without a theme with a dark
///   frame.
fn egui_follows_os(ctx: &Context, root: &RootEnv) -> bool {
    egui_follows_theme(root)
        && match windows::os_of(ctx) {
            Os::Mac => root.mode == ModeChoice::System,
            Os::Windows => root.shows_system_mode(),
            _ => false,
        }
}

/// Gives the running viewport's Windows window its theme again after a change of the OS's mode took the title bar out of
/// it (`style::WindowTheme`). `mode` is what the pass gives the window as a theme of its own, `opens` whether the pass is
/// the viewport's first, `now` the pass's time. While the app owns egui's style there is no `mode`, and a due theme waits
/// until the theme sets the style again.
///
/// A focused Windows window loses the focus and gets it back each time it is given a theme. That ends a press, a drag, a
/// held key and an input method's composition, so the theme waits for the end of each. A window whose title bar the app
/// draws (`WindowChrome::Integrated`) has none to restore and is left alone until it has one.
fn restore_window_theme(ctx: &Context, mode: Option<Mode>, opens: bool, now: f64) {
    if windows::os_of(ctx) != Os::Windows {
        return;
    }
    let (viewport, preference) = (ctx.viewport_id(), style::theme_preference(ctx));
    let (due, holds) =
        PerViewport::<ViewportRecord>::with(ctx, viewport, |record| (record.window_theme.advance(preference, opens, now), record.held.holds()));
    let Some((mode, due)) = mode.zip(due) else { return };
    if windows::shell_of(ctx, viewport).window.chrome == WindowChrome::Integrated {
        return;
    }
    if now < due {
        crate::runtime::egui::repaint::request_after(ctx, viewport, due - now);
    } else if holds || raw_input::button_down(ctx) || keys::any_held(ctx) || ime::any_composing(ctx, viewport) {
        // The events held for the next frame, the release or the end of the composition bring the next pass. A held event
        // can be a press or the start of a composition.
    } else if drag::running(ctx) {
        raw_input::request_repaint_of(ctx, viewport);
    } else {
        PerViewport::<ViewportRecord>::with(ctx, viewport, |record| record.window_theme.restored());
        style::send_window_theme(ctx, mode);
    }
}

/// The input hook: egui runs it before it pushes the viewport, so every step reads only `RawInput` and
/// records keyed by `input.viewport_id`.
pub(crate) fn input_hook(ctx: &Context, input: &mut RawInput, (lifted, admitted): (windows::LiftedButtons, bool)) {
    let viewport = input.viewport_id;
    // H0a: the next injected step joins the input and passes the stages below like real input.
    let injected = crate::runtime::egui::injected::input_hook(ctx, input);
    // H0e: while a press holds the pointer, the system pointer's moves become the endless pointer's, before any stage
    // reads a position; once per frame, as a later pass carries no input.
    crate::runtime::pointer_hold::rewrite(ctx, viewport, &mut input.events);
    let physical_pointers = crate::runtime::egui::injected::physical_pointer_events(ctx, input);
    // H0c: the legacy pinch fold, the text cap and the Control-click mapping, on injected and real input alike, before
    // the one-press rule sees a mapped press and before the IME and key stages read the text.
    raw_input::prepare(ctx, input);
    windows::finish_lifted_input(ctx, input, lifted, admitted);
    // H0b: the OS colour scheme egui's integration reports reaches the system reader.
    crate::runtime::env::system::input_hook(ctx, &input.events);
    // H0d: match egui's font coverage transfer function to the pass's resolved theme mode before egui runs
    // `Fonts::begin_pass`, so dark-on-light and light-on-dark text use the right curve even when the app's mode
    // differs from the OS's.
    let root = frame_root(ctx);
    let mode = root.effective_mode(ctx);
    style::set_text_color_transfer(ctx, mode);
    if egui_follows_os(ctx, &root) {
        style::show_mode_under_system(input, mode);
    }
    PerViewport::<ViewportRecord>::with(ctx, viewport, |record| record.window_theme.note_report(&input.events));
    // From H0 to H3 the events go with the input time each arrived at (`Arrived`): held events keep theirs, and the key
    // stage gives each shortcut its own. egui's events are what these stages leave.
    let mut events = Arrived::take(ctx, input, &physical_pointers, injected.appended);
    receive_handed(ctx, viewport);
    let external_modal = external_modal_open(ctx);
    if external_modal {
        pointer::cancel_press_in(ctx, viewport, craft_behavior::PressCancel::Host);
        input.hovered_files.clear();
        input.dropped_files.clear();
        let left = ime::left_composition(ctx, viewport);
        PerViewport::<ViewportRecord>::with(ctx, viewport, |record| record.held.keep_under_external_modal(&mut events, left));
    } else {
        PerViewport::<ViewportRecord>::with(ctx, viewport, |record| record.held.no_external_modal());
    }
    // H0: one press per pass.
    let frame = pass::frame_nr(ctx, viewport);
    let pass_nr = pass::pass_nr(ctx, viewport);
    let (held_back, restarted) = PerViewport::<ViewportRecord>::with(ctx, viewport, |record| {
        let held_back = raw_input::hold_back_presses(&mut events, frame, &mut record.held);
        (held_back, record.began.is_some_and(|began| pass_nr <= began))
    });
    let handed = !external_modal && hand_to_popup(ctx, viewport, &mut events);
    // The key stage probes captured text presses before the begin hook can clear restarted viewport records.
    if restarted {
        pointer::clear_text_presses(ctx, viewport);
    }
    // H4's touch contact is followed here when a modal layer in another viewport drops the touch events.
    if overlay::modal_elsewhere(ctx, viewport) {
        windows::follow_contact_under_modal(ctx, viewport, &events);
    }
    let waiting = PerViewport::<ViewportRecord>::with(ctx, viewport, |record| record.held.holds());
    let quiet = !waiting && !events.iter().any(|arrived| raw_input::moves_keys(&arrived.event));
    // H3: the key stage strips what the runtime owns; egui decides on a repaint from the events left. The events sent
    // to the focus are counted first, before the IME and key stages take theirs.
    keys::count_sent(ctx, viewport, &events);
    keys::note_ime_presses(ctx, viewport, &events);
    let taken = ime::input_hook(ctx, input, &mut events, waiting);
    let (stripped, mut later, split) = keys::input_hook(ctx, input, &mut events);
    if let Some(split) = split {
        ime::defer_after(ctx, viewport, split, taken, &events, &mut later);
    }
    // H3a: a held key whose release the window never received is released at the start of the next frame's events.
    let lost = windows::lost_key_releases(ctx, viewport, quiet && later.is_empty());
    let let_go = !lost.is_empty();
    later.extend(lost);
    if !later.is_empty() {
        PerViewport::<ViewportRecord>::with(ctx, viewport, |record| record.held.hold_ahead(later));
    }
    // H3b: a press outside the top menu family closes the menu; a primary one goes no further than its dismissal.
    // Keep provenance on the remaining events until egui receives them.
    // The window system brings the window forward for an absorbed press too.
    let physical_press = events.iter().any(Arrived::physical_press);
    let absorbed = overlay::absorb_presses(ctx, viewport, &mut events);
    Arrived::into_input(ctx, events, input);
    // H4: release after an OS resize.
    let (released, caption_pointed) = windows::input_hook(ctx, input, physical_press, absorbed);
    if caption_pointed {
        crate::runtime::egui::input::note_physical_pointer(ctx, viewport);
    }
    if injected.follow || held_back || handed || stripped || let_go || absorbed || released {
        raw_input::request_repaint_of(ctx, viewport);
    }
}

/// Puts the keys and text that `viewport` takes from another window's input behind its held events: a popup window gets
/// what its opener handed it ([`hand_to_popup`]), and an opener gets back what a popup window left.
fn receive_handed(ctx: &Context, viewport: ViewportId) {
    PerViewport::<ViewportRecord>::with(ctx, viewport, |record| record.held.take_back());
    let Some(opener) = windows::typed_from(ctx, viewport) else { return };
    let events = PerViewport::<ViewportRecord>::with(ctx, opener, |record| record.held.take_handed(viewport));
    if !events.is_empty() {
        PerViewport::<ViewportRecord>::with(ctx, viewport, |record| record.held.hold_behind(events));
    }
}

/// Hands the keys and text in `events` to the popup window opened from `viewport` whose text field takes them
/// ([`windows::typing_popup`]). The window system can send them to the opener for some frames after that field took the
/// key focus. The popup window's pass runs inside the opener's, so it reads them in the same frame. Returns whether any
/// event left.
fn hand_to_popup(ctx: &Context, viewport: ViewportId, events: &mut Vec<Arrived>) -> bool {
    if events.is_empty() {
        return false;
    }
    let Some(popup) = windows::typing_popup(ctx, viewport) else { return false };
    let down = keys::pressed_in(ctx, viewport).into_iter().map(|(key, _)| key.to_egui()).collect();
    let mods = keys::mods_in(ctx, viewport).to_egui(windows::os_of(ctx));
    let paste_requested = commands::board::has_pending_paste(ctx, viewport);
    PerViewport::<ViewportRecord>::with(ctx, viewport, |record| record.held.hand_over(popup, events, down, mods, paste_requested))
}

/// The begin hook, where the viewport is current.
pub(crate) fn begin_pass(ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    // The pass this hook begins is not on the running stack yet.
    let viewport = ctx.viewport_id();
    let root_pass = (viewport == ViewportId::ROOT).then(|| pass::pass_nr(&ctx, viewport));
    let first_of_frame = pass::first_of_frame(&ctx);
    crate::runtime::egui::access::report_kept_fault(&ctx, (!first_of_frame).then_some(viewport));
    let frame_input = pass_state::with::<FrameState, _>(&ctx, |state| {
        state.passes_open += 1;
        if state.passes_open == 1 {
            state.outermost_frames += u64::from(first_of_frame);
            state.outside_root = root_pass.is_none();
        }
        if let Some(nr) = root_pass {
            state.root_passes_hooked = nr + 1;
        }
        state.input.clone()
    });
    note_drawing(&ctx, viewport, true);
    // H5: read the clock once; the runtime cancelled a captured press since this viewport's last pass.
    let now = pass::now(&ctx);
    let (pass_nr, frame_nr) = (pass::pass_nr(&ctx, viewport), ctx.cumulative_frame_nr_for(viewport));
    // egui drops a child viewport that a pass of its parent leaves out, and counts the passes of the viewport it opens
    // again under that id from zero. Its window stays open, and so do its records: a stamp from before the restart can
    // equal the number of a later pass.
    let restarted = PerViewport::<ViewportRecord>::with(&ctx, viewport, |record| record.began.replace(pass_nr).is_some_and(|began| pass_nr <= began));
    if restarted {
        forget_restarted(&ctx, viewport);
    }
    let (elapsed, cancelled) = PerViewport::<ViewportRecord>::with(&ctx, viewport, |record| {
        // The events this frame's input hook held arrived at the frame's input time.
        record.held.stamp(now);
        let elapsed = record.now.replace(now).map_or(0.0, |previous| (now - previous).max(0.0));
        (elapsed, std::mem::take(&mut record.press_cancelled))
    });
    pass_state::hold(&ctx);
    pass_state::begin_running(&ctx, PassFacts { viewport, pass_nr, frame_nr, now, elapsed });
    if root_pass.is_some() && pass::first_of_frame(&ctx) {
        prune_closed(&ctx);
        rescale_to_window(&ctx, now);
    }
    crate::runtime::egui::text_fields::drop_past_limits(&ctx);
    if cancelled {
        raw_input::stop_dragging(&ctx);
    }
    // H5: this viewport's window info; a press H3 dropped under a modal raises the modal's window.
    windows::begin(&ctx);
    // H5: the pointer snapshot, before any component runs.
    let input = frame_input.unwrap_or_else(|| FrameInput::new(RootEnv::fallback(&ctx)));
    pointer::begin(&ctx, frame_hit(&ctx), input.latched);
    let begins: Vec<fn(&Context)> = pass_state::with::<FrameState, _>(&ctx, |state| state.begins.values().copied().collect());
    for hook in begins {
        hook(&ctx);
    }
    drag::begin(&ctx);
    // H5: install the root `Env` and the theme styles' direction from `FrameInput.root`.
    let env = Env::from_root(&ctx, &input.root, input.host, scale::pixels_per_point(&ctx));
    style::set_theme_direction(&ctx, ui, env.direction.is_rtl());
    // egui's own style follows the theme only in an app that asks for it: another app keeps the style it set.
    let mut window_mode = None;
    if egui_follows_theme(&input.root) {
        let colors = style::ThemeColors::new(&env.tokens.color, env.tokens.contrast());
        let (mode, follows_os) = (input.root.effective_mode(&ctx), egui_follows_os(&ctx, &input.root));
        style::set_theme_visuals(&ctx, ui, mode, follows_os, colors);
        window_mode = (!follows_os).then_some(mode);
    }
    restore_window_theme(&ctx, window_mode, pass_nr == 0, now);
    Env::set_root(&ctx, viewport, env.clone());
    if viewport == ViewportId::ROOT {
        windows::follow_app_icon(&ctx, env.view().app_icon());
    }
    drop(Env::install_for(ui, env));
    // H7: focus moves and the press classification, then the pass's intents, then the wheel split.
    focus::begin(&ctx, input.root.tab_all_controls || windows::os_of(&ctx) != Os::Mac, input.root.dialog_tab, input.root.dialog_focus);
    ime::begin(&ctx, focus::focused_rec(&ctx).filter(|rec| rec.stop.text).map(|rec| rec.stop.root));
    // Lead-1: an Escape over a captured press cancels the press and reaches no component. Any other Escape the key
    // stage took ends egui's own drag, as egui's Escape would have before any widget runs, and a secondary press that
    // nothing captured.
    // A drag whose release was seen is only waiting for its drop to be delivered: an Escape no longer cancels it.
    let dragging = drag::cancellable(&ctx);
    let escapes = keys::begin(&ctx, pointer::press_captured(&ctx) || dragging);
    if escapes.cancels_press {
        pointer::cancel_press(&ctx, craft_behavior::PressCancel::Escape);
        if dragging {
            drag::cancel(&ctx, craft_behavior::CancelReason::Escape);
        }
    } else if escapes.to_components > 0 {
        raw_input::stop_dragging(&ctx);
        pointer::end_secondary_press(&ctx);
    }
    memory::apply_shown_writes(&ctx, viewport, restarted);
    wheel::begin(&ctx, input.root.pointer_scoped_field_wheel);
    // H7: shortcuts the owner allows, through the gate.
    commands::begin(&ctx);
    access::begin_live_pass(&ctx, restarted);
}

/// The end hook.
pub(crate) fn end_pass(ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    commands::end(&ctx);
    access::end_live_pass(&ctx);
    let written = crate::runtime::egui::access::order_children(&ctx);
    toast::end_pass(&ctx);
    crate::runtime::tip::end_pass(&ctx);
    // Every taker of the pass has run, and the layers and the focus are the pass's still.
    keys::hand_on_cancel(&ctx);
    keys::release_on_escape(&ctx);
    overlay::end_pass(&ctx);
    // Resolve the drop against the current layer order, not the preceding pass's stack.
    drag::end_pass(&ctx);
    cursor::end_pass(&ctx);
    let painter = pass_state::with::<FrameState, _>(&ctx, |state| state.frame_layers);
    if let Some(paint_frame_layers) = painter {
        paint_frame_layers(&ctx);
    }
    windows::keep_lifted_paint(&ctx);
    // The layers are ordered for the pass now, a dialog that first showed in it included.
    crate::runtime::egui::access::hide_behind_modal(&ctx, &written);
    crate::runtime::sampler::end_pass(&ctx);
    focus::end(&ctx);
    keys::claim_dropdown_keys(&ctx);
    access::end_live_focus(&ctx);
    let sweeps: Vec<fn(&Context)> = pass_state::with::<FrameState, _>(&ctx, |state| state.sweeps.values().copied().collect());
    for sweep in sweeps {
        sweep(&ctx);
    }
    // Evict shown memory by id and queue the evicted slots (7.2).
    memory::evict(&ctx);
    layout_memory::end_hook(&ctx);
    motion::end_pass(&ctx);
    windows::end(&ctx);
    pointer::end_pass(&ctx);
    ime::end_pass(&ctx);
    crate::runtime::egui::sizing::note_foreign(&ctx);
    pass_state::with::<FrameState, _>(&ctx, |state| state.passes_open = state.passes_open.saturating_sub(1));
    note_drawing(&ctx, ctx.viewport_id(), false);
    #[cfg(feature = "testing")]
    crate::runtime::egui::access::check_parents_acyclic(&ctx);
    pass_state::end_running(&ctx);
    pass_state::release(&ctx);
}
