//! `WindowHost`: the one multi-window driver. It owns `ShellInfo`, refreshes each viewport's `WindowInfo`, releases
//! a press after an OS resize (H4), raises a modal's window for a blocked press (H5), opens viewport mounts, keeps
//! window placement in `craft_window::restore::Store`, routes a root close through the platform quit from the app's
//! `logic`, and maps pointers to desktop space for drags that cross windows.

use crate::runtime::cursor;
use crate::runtime::egui::input::{self as raw_input, RawInput};
use crate::runtime::egui::{injected, pass, repaint, root, viewports};
use crate::runtime::frame::PerViewport;
use crate::runtime::ime;
use crate::runtime::overlay;
use crate::runtime::pass_state;
use craft_behavior::{Cursor, CursorIcon, CursorPriority};
use craft_host::target::{Backend, Caps, EdgeInsets, Os, ShellInfo, WindowChrome, WindowKind, WindowState};
use craft_window::desktop::Desktop;
use craft_window::native::NativeWindow;
use craft_window::policy::{Captions, Decision, Frame, LayoutWatch};
use craft_window::restore::Store;
use craft_window::system::{HeldButtons, WindowSystem};
use egui::{Context, Id, Pos2, Rect, Vec2, ViewportId};
use std::sync::{Arc, Mutex};

pub use crate::runtime::egui::injected::{InjectedPointer, Released};
pub use crate::runtime::egui::screenshot::{ScreenshotError, ScreenshotFacts, ScreenshotSlot};

mod band;
mod hit;
mod host;
mod native;
mod placement;
mod shell;
mod spec;
mod viewport;

pub use band::{OnMoveBand, band_keeps_arrow, band_stands, follow_band};
pub(crate) use band::{answered_by_platform, band_stands_in};
pub use hit::{CaptionRegions, HitSink, ResizeEdge, WindowHit};
pub(crate) use hit::{hit_sink_installed, note_exclusive};
use hit::{publish_regions, replay_caption_events};
pub use host::{KeyEquivalent, WindowFacts, WindowHost};
pub(crate) use host::{clear_source_pointer, end_tracked_move, note_moved_pointer, note_source_pointer, system_pointer, system_primary_held};
#[cfg(windows)]
#[doc(hidden)]
pub use native::route_root;
pub use native::{WindowAction, act, double_click_action};
use placement::record_placement;
pub(crate) use shell::base_shell;
#[doc(hidden)]
pub use shell::os_of;
#[doc(hidden)]
pub use shell::shell_of;
use shell::{refresh, window_info};
#[cfg(feature = "testing")]
pub(crate) use shell::{set_chrome, set_os};
use spec::{AppState, chrome_of};
pub use spec::{WindowLevel, WindowSpec};
pub(crate) use viewport::{PopupOpen, ViewportOpen, close_popup, place_popup, show_popup, show_viewport, take_close_request, unplaced};
#[cfg(feature = "suite")]
pub(crate) use viewport::{dialog_position, recreated_window_state, restored_size, tool_window_recreated, x11_window_type};

/// Seconds between writes of a changed placement store.
#[cfg(not(target_arch = "wasm32"))]
const FLUSH_SECONDS: f64 = 1.0;
/// How soon a pass looks again whether the placement write in flight has finished.
#[cfg(not(target_arch = "wasm32"))]
const SAVE_POLL_SECONDS: f64 = 0.1;

/// Seconds after an app-modal layer opens until its window takes the keyboard from a window it blocks: an OS dialog
/// the app opens with the modal (a file dialog) takes the focus a little later, and a focus request sent before then
/// could bring the modal's window over it.
const MODAL_FOCUS_WAIT: f64 = 0.2;

/// How long, in seconds, the app is not away after a popup window that had the OS focus closed and handed it back to
/// the window it was opened from: the OS takes the focus from the closed window at once and gives it to the opener
/// only once it ran the request, a frame or more later.
const FOCUS_HANDOFF_WAIT: f64 = 0.5;

/// Install-time inputs and the cross-window records of one context.
#[derive(Default)]
pub(crate) struct Shared {
    /// The opacity requests since the last [`take_sent`], for trials: the platform applies them out of reach.
    #[cfg(feature = "testing")]
    sent: Vec<(ViewportId, WindowAction)>,
    shell: Option<ShellInfo>,
    /// The app id from `InstallSpec::app_id`, which every OS window carries; empty when the app set none.
    app_id: String,
    system: Option<Arc<dyn WindowSystem>>,
    store: Option<Arc<Mutex<Store>>>,
    /// The system pointer read in `set_input`.
    system_pointer: Option<Pos2>,
    /// The mouse buttons and the command modifier as the system told them in `set_input`; `None` where it does not.
    system_buttons: Option<HeldButtons>,
    system_command: Option<bool>,
    /// The keys each viewport's key stage holds pressed, with separate system read histories from `set_input`.
    system_keys: Vec<KeyRead>,
    /// The interface zoom in `set_input`, which the root's input measured its window at: a zoom change the pass applies
    /// comes after that measurement.
    input_zoom: Option<f32>,
    /// The window the OS moves for a drag it was handed where the platform tracks such moves
    /// ([`Caps::OS_MOVES_TRACKED`]), until the move ends.
    tracked_move: Option<ViewportId>,
    /// The pointer of the viewport a drag started in, in desktop points, for platforms that tell no system pointer.
    source_pointer: Option<Pos2>,
    /// Containers whose viewport the OS asked to close in this root frame.
    close_requests: Vec<Id>,
    /// Where a root close that found a text field in focus stands.
    close_commit: CloseCommit,
    /// When the placement store was last written ([`flush_store`]).
    #[cfg(not(target_arch = "wasm32"))]
    last_flush: f64,
    /// The placement store's write in flight, if any ([`flush_store`]).
    #[cfg(not(target_arch = "wasm32"))]
    saving: Option<std::thread::JoinHandle<std::io::Result<u64>>>,
    /// The root window's frame and its caption layout watch, from `InstallSpec::frame`.
    root_frame: Option<Frame>,
    layouts: Option<LayoutWatch>,
    /// The desktop the installed frame decision was made for (`Decision::desktop`); `None` without a decision.
    desktop: Option<Desktop>,
    /// Whether the root window had focus in the last root pass.
    root_focused: bool,
    /// The app's state as the last root frame's windows reported it, which its palettes follow.
    app: AppState,
    /// The windows [`show_viewport`] showed in this root frame: with the root's, the app's windows. [`follow_activity`]
    /// takes them at the end of the root pass, inside which every child window's pass ran.
    shown: Vec<ViewportId>,
    /// The open tool windows and their owners, in mount order.
    tool_windows: Vec<(ViewportId, ViewportId)>,
    /// Whether a document window showed in the last root frame: it is how a windowless root knows its last one went.
    had_documents: bool,
    /// Whether a windowless root still has to be asked to close for its last document window: a modal layer holds it.
    end_pending: bool,
    /// Whether a palette window stood lowered under an app-modal layer in this frame.
    lowered: bool,
    /// Where the raise of the modal's window above the palettes it lowered stands.
    raise: Raise,
    /// The pass time at which the modal's window takes the keyboard from a window it blocks, until then.
    modal_focus: Option<f64>,
    /// The app-modal and popup layers the root window showed in the last root pass, which the palette windows yield to
    /// ([`PalettesYield::hides`]).
    palettes_yield: PalettesYield,
    /// The app's windows from the one focused longest ago to the one focused last: the stacking order of
    /// overlapping windows.
    stacking: Vec<ViewportId>,
    /// The windows that receive a press, with its button, root frame and root pass, in this root frame and the last.
    presses: Vec<(ViewportId, egui::PointerButton, (u64, u64))>,
    /// The pass time until which a closed popup window's focus is on its way to the window it was opened from
    /// ([`FOCUS_HANDOFF_WAIT`]); cleared once a window of the app reports the focus.
    focus_handoff: Option<f64>,
    /// The popup windows that opened to take the OS focus, each with the pass time until which the focus is on its way
    /// to it ([`FOCUS_HANDOFF_WAIT`]); each is dropped once its window reports the focus, closes or is no longer shown,
    /// or its wait is over.
    focus_opening: Vec<(ViewportId, f64)>,
    /// The windows a palette shown again hands the focus back to, each with that palette and the pass time until which
    /// the focus is on its way ([`FOCUS_HANDOFF_WAIT`]); each is dropped once its window reports the focus, closes or
    /// is no longer shown, a third window has the focus, the user moves the focus, or its wait is over.
    focus_returning: Vec<(ViewportId, ViewportId, f64)>,
    /// The focus returns decided before the window that gets the focus back ran its pass in the frame: each window,
    /// with the palette that gives the focus back and the pass time until which it may, takes the focus in its own pass
    /// unless that pass sees it minimized.
    focus_return_pending: Vec<(ViewportId, ViewportId, f64)>,
}

/// One viewport's window record.
#[derive(Default)]
pub(crate) struct Record {
    facts: Option<viewports::Facts>,
    /// The input hook finds a held key with an answer or no read yet ([`let_go_keys`]): the pass asks for a poll.
    poll_keys: bool,
    /// The keys a synthetic release lets go, whose presses are dropped until admission starts a new hold, or a real
    /// release or focus loss clears the record. Typed-only events match typed keys before physical keys; a release
    /// owned by a live hold reaches the key stage.
    released_keys: Vec<(egui::Key, Option<egui::Key>)>,
    /// The measured traffic-lights inset, kept until the scale changes or full screen ends.
    lights: craft_window::mac::Cache,
    /// What the OS reserves at the window's edges, once measured.
    insets: Option<EdgeInsets>,
    kind: Option<WindowKind>,
    /// The last builder's Windows tool-window flag.
    tool_window: Option<bool>,
    /// The viewport that opened this window.
    owner: Option<ViewportId>,
    /// The next focused pass announces the window's title.
    announce_focus: bool,
    chrome: Option<WindowChrome>,
    /// The caption buttons the app draws in this window.
    captions: Option<Captions>,
    /// The level the window was opened with or last set to; a palette's egui level follows the app's state.
    level: Option<WindowLevel>,
    /// Whether the window is hidden because the app's state hides it (a palette while the main window is minimized or
    /// the root window shows an app-modal layer or a popup over it).
    hidden: bool,
    /// After the app's state showed the hidden window again: the window that had the OS focus then, and the pass time
    /// until which the focus goes back to it if the shown window takes it ([`FOCUS_HANDOFF_WAIT`]). Showing a window
    /// that was open before activates it on Windows and macOS.
    focus_back: Option<(ViewportId, f64)>,
    /// The root frame in which the window's own pass last read its facts.
    facts_frame: Option<u64>,
    /// The buttons that are down as the viewport's events left the input hook.
    buttons_down: Vec<egui::PointerButton>,
    /// The buttons whose releases the input hook added to the pass's events because the platform sent none.
    synthesized_releases: Vec<egui::PointerButton>,
    /// The touch contact egui turns into the pointer and its primary press, while it is down. The system's mouse
    /// button state does not show that press.
    touch: Option<egui::TouchId>,
    /// The contact before this input's events, when the modal path followed them before the key stage.
    touch_before: Option<Option<egui::TouchId>>,
    /// Whether the user can resize the window; unknown for a window not opened by `show_viewport`.
    resizable: Option<bool>,
    /// Whether the window was opened hidden and its first pass has not run yet.
    awaiting_first_paint: bool,
    /// The last OS move or resize the window was handed.
    handoff: Option<HandOff>,
    /// The geometry last written to the placement store, so an unchanged window writes nothing.
    placed: Option<Geometry>,
    last_pos: Option<Pos2>,
    last_inner_size: Option<Vec2>,
    /// The window procedure's hit test, once the platform layer installed it.
    sink: Option<HitSink>,
    /// The title the window was opened with, which finds its OS window.
    title: Option<String>,
    /// The OS window, once found.
    native: Option<NativeWindow>,
    /// The pass of the last failed search for the OS window, so the search repeats only every `SEARCH_EVERY` passes.
    searched: Option<u64>,
    /// The opacity the window was last set to; 1 is opaque.
    opacity: Option<f32>,
    /// The app runs the window's move from its move band (a dock window's title row, whose move docks the window), so a
    /// press on the band must reach it and the operating system's move loop is not started from the hit test. Set from
    /// the mount's `ViewportOpen::moved_by_app` before each of the window's passes, its first included.
    moved_by_app: bool,
    /// While the app moves the window: the desktop pointer, at the pressed point of the window where the move last put
    /// it. The window's reported place lags the move.
    moved_pointer: Option<Pos2>,
    /// The `movable` flag last set on the OS window.
    movable_applied: Option<bool>,
    /// Where a window `show_viewport` opened is as far as its caller knows: its outer top-left corner and inner size,
    /// as its own pass last saw them, or as [`act`] last commanded. A caller that records the window's place records
    /// this one, so a caller that follows the window places it here and sends it nothing.
    known: Option<Rect>,
    /// Whether the window's own pass last saw it minimized, maximized or full screen. Its own pass reads the window
    /// now; the facts the root's input lists for it can be passes older (wordcraft#8838), so a known place taken from a
    /// maximized window is never read as a normal window that moved.
    known_held: bool,
    /// The place the window's own pass last saw. Where the platform tells no window position (Wayland) its corner is
    /// the origin and its size is the pass's content rect's.
    seen: Option<Rect>,
    /// The smallest inner size its caller asks for, as the window's builder carries it.
    min_size: Option<Vec2>,
    /// For a popup window ([`show_popup`]): the window its layer was opened from, while the layer shows.
    opener: Option<ViewportId>,
    /// The window an Escape nothing in this one takes goes to: the one it was opened from, where its spec says so
    /// (`WindowSpec::hands_on_cancel`).
    cancel_to: Option<ViewportId>,
}

/// The raise of the window holding an app-modal layer above the palettes the modal lowered. The raise goes out in the
/// frame after a palette was built lowered: a raise in the same frame may reach the OS before the palette's new level
/// does, and the palette, made an ordinary window after it, would stand in front again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Raise {
    /// No palette has stood lowered under the open modal yet, or no modal is open.
    #[default]
    Waiting,
    /// A palette stood lowered in the last frame: the modal's window is raised in this one.
    Due,
    /// The modal's window was raised.
    Done,
}

/// Passes between searches for an OS window that was not found.
const SEARCH_EVERY: u64 = 20;

/// An OS move or resize started in the pass `pass`: the OS keeps the press and sends no release. `released` is the
/// pass whose input the runtime ended the press in.
#[derive(Clone, Copy)]
struct HandOff {
    pass: u64,
    released: Option<u64>,
}

/// The window facts a placement keeps.
#[derive(Clone, Copy, PartialEq)]
struct Geometry {
    inner: Rect,
    outer: Option<Rect>,
    scale: Option<f32>,
    /// The interface zoom the rects are recorded at.
    zoom: f32,
    maximized: bool,
    fullscreen: bool,
}

fn shared<R>(ctx: &Context, f: impl FnOnce(&mut Shared) -> R) -> R {
    pass_state::with::<Shared, _>(ctx, f)
}

/// The opacity requests made since the last call: a trial's window action stream, as the platform applies them where
/// no egui command shows them.
#[cfg(feature = "testing")]
pub(crate) fn take_sent(ctx: &Context) -> Vec<(ViewportId, WindowAction)> {
    shared(ctx, |shared| std::mem::take(&mut shared.sent))
}

/// Whether the OS resizes `viewport`'s window from a frame of its own: it draws the frame (macOS `Inset`, a titled
/// window under the app's bar) and the window is resizable. A window its caller sizes opens not resizable, so the OS
/// leaves it to the app's grips.
pub(crate) fn os_resizes(ctx: &Context, viewport: ViewportId) -> bool {
    let chrome = shell_of(ctx, viewport).window.chrome;
    chrome == WindowChrome::Inset && PerViewport::<Record>::with(ctx, viewport, |record| record.resizable != Some(false))
}

/// The window an Escape nothing in the running viewport's window takes goes to (`WindowSpec::hands_on_cancel`).
pub(crate) fn cancel_to(ctx: &Context) -> Option<ViewportId> {
    PerViewport::<Record>::with_existing(ctx, pass::current_viewport(ctx), |record| record.cancel_to).flatten()
}

/// Whether the app runs the move of `viewport`'s window (`Overlay::moved_by_app`).
pub(crate) fn app_moves(ctx: &Context, viewport: ViewportId) -> bool {
    PerViewport::<Record>::with(ctx, viewport, |record| record.moved_by_app)
}

/// Called by `install`: keeps the shell, the app id, the OS services and the placement store.
pub(crate) fn install(
    ctx: &Context,
    shell: ShellInfo,
    system: Arc<dyn WindowSystem>,
    store: Option<Arc<Mutex<Store>>>,
    frame: Option<Decision>,
    app_id: String,
) {
    // The watch may read the desktop's settings, so it is built outside the lock.
    let layouts = frame.as_ref().map(LayoutWatch::new);
    shared(ctx, |shared| {
        shared.shell = Some(shell);
        shared.app_id = app_id;
        shared.system = Some(system);
        shared.store = store;
        shared.input_zoom = None;
        match frame.zip(layouts) {
            Some((decision, layouts)) => keep_root_frame(shared, decision, layouts),
            None => {
                shared.desktop = None;
                shared.root_frame = None;
                shared.layouts = None;
            }
        }
    });
}

/// Keeps `decision` as the root window's frame: the frame and desktop [`WindowHost::frame`] and
/// [`WindowHost::desktop`] read, the caption layout watch `layouts` built for it, and the root shell window's chrome.
/// `install` and [`WindowHost::set_root_frame`] both keep their decision through it.
fn keep_root_frame(shared: &mut Shared, decision: Decision, layouts: LayoutWatch) {
    shared.shell = shared.shell.take().map(|shell| {
        let window = (*shell.window).clone().chrome(chrome_of(&decision.frame));
        shell.window(window)
    });
    shared.desktop = Some(decision.desktop);
    shared.root_frame = Some(decision.frame);
    shared.layouts = Some(layouts);
}

/// Before the pass, from `set_input`, outside every egui lock: reads the OS services and refreshes the window
/// info of every viewport the last root input reported. The system tells the pointer in its own points; egui's are
/// those divided by the interface zoom, the one the coming frame's window facts were measured at. Keys with a
/// released record are read too, so a new press in this frame has a current answer before the input hook runs.
pub(crate) fn set_input(ctx: &Context) {
    let system = shared(ctx, |shared| shared.system.clone());
    let zoom = ctx.zoom_factor();
    let pointer = system.as_ref().and_then(|system| system.desktop_pointer()).map(|[x, y]| Pos2::new(x, y) / zoom);
    let buttons = system.as_ref().and_then(|system| system.buttons_held());
    let command = system.as_ref().and_then(|system| system.command_held());
    let mut discard = false;
    let mut pressed = Vec::new();
    for (viewport, facts) in viewports::reported(ctx) {
        refresh(ctx, viewport, facts);
        discard |= ime::take_discard(ctx, viewport);
        for (key, _) in crate::runtime::keys::pressed_in(ctx, viewport) {
            pressed.push((viewport, key));
        }
        let released = PerViewport::<Record>::with(ctx, viewport, |record| record.released_keys.clone());
        for (key, _) in released {
            if let Some(key) = craft_keymap::Key::from_egui(key)
                && !pressed.contains(&(viewport, key))
            {
                pressed.push((viewport, key));
            }
        }
    }
    let told: Vec<_> = pressed
        .into_iter()
        .map(|(viewport, key)| (viewport, key, system.as_ref().and_then(|system| system.key_held(key.to_egui().name()))))
        .collect();
    shared(ctx, |shared| {
        shared.system_pointer = pointer;
        shared.system_buttons = buttons;
        shared.system_command = command;
        shared.input_zoom = Some(zoom);
        shared.system_keys = follow_key_reads(&shared.system_keys, &told);
    });
    if discard && let Some(system) = &system {
        system.discard_marked_text();
    }
}

/// Whether the system reports `button` up in `viewport` while egui may still hold it, so H4 adds its release: the
/// system reports the buttons it holds, a test or script does not hold the button, and the button is not the primary
/// press of a touch contact (`touching`), which the system does not report.
fn let_go_by_system(ctx: &Context, viewport: ViewportId, held: Option<HeldButtons>, button: egui::PointerButton, touching: bool) -> bool {
    held.is_some_and(|held| !held.contains(held_of(button)))
        && !injected::held_button(ctx, viewport, button)
        && !(touching && button == egui::PointerButton::Primary)
}

/// The buttons in `buttons` that the system reports up in `viewport`, whose releases H4 adds after the key stage when
/// the input has no button event of its own. The key stage reads them as let go before such an input's events.
pub(crate) fn let_go_before_input(ctx: &Context, viewport: ViewportId, buttons: &[egui::PointerButton]) -> Vec<egui::PointerButton> {
    let held = shared(ctx, |shared| shared.system_buttons);
    let touching = PerViewport::<Record>::with(ctx, viewport, |record| record.touch_before.unwrap_or(record.touch).is_some());
    buttons.iter().copied().filter(|button| let_go_by_system(ctx, viewport, held, *button, touching)).collect()
}

/// The place among `events` of the event that ends the pointer contact, unless the system reports the primary button
/// held or a test or script holds it. An unknown system snapshot does not keep the contact held. The key stage stops
/// counting the contact's press at that event, even if egui still holds it, so an Alt pressed and released before it
/// in the same input still modifies the drag.
pub(crate) fn let_go_at_touch_end(ctx: &Context, viewport: ViewportId, events: &[raw_input::Arrived]) -> Option<usize> {
    let mut contact = PerViewport::<Record>::with(ctx, viewport, |record| record.touch_before.take().unwrap_or(record.touch));
    let held = shared(ctx, |shared| shared.system_buttons);
    if held.is_some_and(|held| held.contains(HeldButtons::PRIMARY)) || injected::held_button(ctx, viewport, egui::PointerButton::Primary) {
        return None;
    }
    events.iter().position(|arrived| {
        let touching = contact.is_some();
        let still_touching = follow_touch([&arrived.event], &mut contact);
        touching && !still_touching
    })
}

/// The system's latest answer and read history for a live hold or released record in one viewport. The read runs
/// before the input hook, so a released key's new press can use this frame's down answer.
#[derive(Clone, Copy, Debug, PartialEq)]
struct KeyRead {
    /// The viewport whose key stage holds the key or keeps its released record.
    viewport: ViewportId,
    /// The key, as the key stage holds it (its physical key, or its typed key without one).
    key: craft_keymap::Key,
    /// Whether a read reports the key down since its press or last unanswered read. A key with no down read stays
    /// held: the system may report every key up when this app cannot read key states.
    seen_down: bool,
    /// Whether the latest read returns a key state; an unanswered key needs no idle poll. With `seen_down` and zero
    /// `up_reads`, the latest read reports the key down and admits a new press after a synthetic release.
    answered: bool,
    /// The consecutive reads that report the key up.
    up_reads: u8,
}

/// The consecutive up reads a held key in one viewport needs after a down read before [`let_go_keys`] lets it go.
/// Two reads give a late release another input to arrive in; a release buffered for a later frame still prevents a
/// synthetic release after this count is reached.
const KEY_UP_READS: u8 = 2;

/// Seconds between the passes that read the system's key state while a key is held and the window is otherwise idle.
const KEY_POLL_SECONDS: f64 = 0.1;

/// The key reads after `told`, with each viewport's live and released keys and their latest answers. A down answer
/// starts the up count over, an up answer counts one more read, and no answer clears the history and stops idle
/// polling of that key.
fn follow_key_reads(before: &[KeyRead], told: &[(ViewportId, craft_keymap::Key, Option<bool>)]) -> Vec<KeyRead> {
    told.iter()
        .map(|&(viewport, key, down)| {
            let (seen_down, up_reads) =
                before.iter().find(|read| read.viewport == viewport && read.key == key).map_or((false, 0), |read| (read.seen_down, read.up_reads));
            KeyRead {
                viewport,
                key,
                seen_down: down.is_some() && (seen_down || down == Some(true)),
                answered: down.is_some(),
                up_reads: if down == Some(false) { up_reads.saturating_add(1) } else { 0 },
            }
        })
        .collect()
}

/// H0e, in the input hook before the key stage. The window does not always receive a key's release: an input method can take
/// it on macOS, and the key then stays down in egui and the key stage (a held Space keeps the Hand tool). Each key the key
/// stage holds in `viewport` with a down read followed by [`KEY_UP_READS`] consecutive up reads is let go once, before
/// `events`, with its typed key and its physical key, as a real release does. A key with no down read since its press or
/// last unanswered read stays held. A press in `events` or `held` starts a new hold only if its held identity matches no
/// live hold, including holds earlier presses in this input start. Explicit repeats start no hold unless admission clears
/// their repeat flag. A new hold starts only this viewport's count over and keeps a current down read. A key event in either
/// prevents a synthetic release of its held key, as matched by the key stage after conversion to craft-keymap keys. Dropped
/// window input, injected holds and a modal layer in another viewport also prevent synthetic releases. An injected hold of
/// either the typed key or the physical key prevents release and idle polling. From a key's press until its release, live
/// window input requests a pass every [`KEY_POLL_SECONDS`], so the reads come in an idle window, unless injected input holds
/// the key or that key has an unanswered read. The next real release and any repeat presses of a synthetically released key
/// are dropped, along with one text event immediately after each dropped press. A press matching a released record starts a
/// new hold if injected input holds its physical or typed key, this viewport's latest platform read reports that record's
/// key down, or a release of the incoming press's normalized identity follows in the same delivered prefix (or the
/// same buffered suffix for pending scans); its repeat flag is cleared so the key stage records the hold. Delivered
/// events, buffered events and tap lookahead use the same admission rules, add fresh holds and consume intervening
/// releases. A focus loss stops tap lookahead. A release already owed to another hold rejects a remapped tap. An
/// admitted tap keeps its press, text and release even when the platform reads the key up. If speculative work exhausts
/// the batch budget, the whole plan uses only down reads and injected holds for admission; tap-only presses may be
/// dropped. Otherwise the press is a stale repeat, whatever its repeat flag, and keeps the record. A real release or
/// focus loss clears the record. Release ownership matches live held keys and released records together, with typed
/// matches before physical fallbacks. Modal-blocked and composition-guarded presses leave released records intact and
/// remain in the stream for those stages to filter. New presses use normalized physical-or-typed identity to
/// distinguish holds. A new press adds its held identity to the live holds, and a kept release ends that hold for the events
/// after it in `events`. Matching for synthetic releases also adds fresh holds and consumes each released hold in order
/// through `events` and `held`, so successive typed-only releases can end separate holds of the same typed key. A focus loss
/// in `events` or `held` prevents synthetic releases and new released records, since the key stage lets every held key go
/// when the focus loss arrives. Delivered focus loss also clears this viewport's read history; buffered focus loss preserves
/// it until delivery. Returns whether it changes an event or adds or removes one.
pub(crate) fn let_go_keys(ctx: &Context, viewport: ViewportId, events: &mut Vec<raw_input::Arrived>, held: &[egui::Event]) -> bool {
    let pressed: Vec<(egui::Key, Option<egui::Key>)> = crate::runtime::keys::pressed_in(ctx, viewport)
        .into_iter()
        .map(|(key, typed)| (key.to_egui(), typed.map(craft_keymap::Key::to_egui)))
        .collect();
    let reads = shared(ctx, |shared| shared.system_keys.clone());
    let delivered = events.len();
    let all_events: Vec<_> = events.iter().map(|arrived| &arrived.event).chain(held.iter()).collect();
    let admitted: Vec<_> = PerViewport::<Record>::with(ctx, viewport, |record| record.released_keys.clone())
        .into_iter()
        .filter(|&(key, typed)| {
            injected_holds_key(ctx, viewport, key, typed)
                || reads
                    .iter()
                    .any(|read| read.viewport == viewport && read.key.to_egui() == key && read.answered && read.seen_down && read.up_reads == 0)
        })
        .collect();
    let modal = overlay::modal_elsewhere(ctx, viewport);
    let guarded_keys = ime::guarded_keys(ctx, viewport, &all_events, delivered);
    let plan = PerViewport::<Record>::with(ctx, viewport, |record| {
        raw_input::plan_key_events(
            &all_events,
            delivered,
            &pressed,
            &mut record.released_keys,
            |hold| admitted.contains(&hold),
            |at| modal || guarded_keys.get(at).copied().unwrap_or(false),
        )
    });
    let pending: Vec<_> = all_events
        .iter()
        .zip(&plan)
        .skip(delivered)
        .filter_map(|(event, action)| {
            if *action == raw_input::KeyEventAction::Drop {
                return None;
            }
            let mut event = (*event).clone();
            if *action == raw_input::KeyEventAction::Promote {
                raw_input::start_key_hold(&mut event);
            }
            Some(event)
        })
        .collect();
    let mut changed = false;
    let mut drop_next_text = false;
    let mut next = plan.iter();
    events.retain_mut(|arrived| {
        let action = next.next().copied().unwrap_or(raw_input::KeyEventAction::Keep);
        if std::mem::take(&mut drop_next_text) && matches!(arrived.event, egui::Event::Text(_)) {
            changed = true;
            return false;
        }
        if action == raw_input::KeyEventAction::Drop {
            drop_next_text = !raw_input::is_key_release(&arrived.event);
            changed = true;
            return false;
        }
        if action == raw_input::KeyEventAction::Promote {
            changed |= raw_input::start_key_hold(&mut arrived.event);
        }
        true
    });
    // Delivered focus loss clears the old hold's reads even if focus and a new press follow in this batch.
    // A buffered focus loss only suppresses synthesis until the key stage actually receives it.
    if events.iter().any(|arrived| matches!(arrived.event, egui::Event::WindowFocused(false))) {
        shared(ctx, |shared| shared.system_keys.retain(|read| read.viewport != viewport));
    }
    let all = || events.iter().map(|arrived| &arrived.event).chain(pending.iter());
    if crate::runtime::frame::window_input(ctx) == crate::runtime::frame::WindowInput::Dropped
        || all().any(|event| matches!(event, egui::Event::WindowFocused(false)))
    {
        return changed;
    }
    let mut live = pressed.clone();
    let first_presses: Vec<_> = all()
        .filter_map(|event| {
            if raw_input::is_key_release(event) {
                if let Some(at) = raw_input::held_key_of(event, &live) {
                    live.remove(at);
                }
                return None;
            }
            let hold = raw_input::first_press_hold(event, &live)?;
            live.push(hold);
            Some(hold)
        })
        .collect();
    // Each event matches the remaining holds, including fresh presses. Only original holds index `pressed`.
    let mut remaining = pressed.clone();
    let mut indices: Vec<_> = (0..pressed.len()).map(Some).collect();
    let matched: Vec<(usize, bool)> = all()
        .filter_map(|event| {
            if let Some(hold) = raw_input::first_press_hold(event, &remaining) {
                remaining.push(hold);
                indices.push(None);
                return None;
            }
            let at = raw_input::held_key_of(event, &remaining)?;
            let index = indices.get(at).copied().flatten();
            let release = raw_input::is_key_release(event);
            if release {
                remaining.remove(at);
                indices.remove(at);
            }
            index.map(|index| (index, release))
        })
        .collect();
    let holding = !first_presses.is_empty() || (0..pressed.len()).any(|at| !matched.contains(&(at, true)));
    if !holding {
        return changed;
    }
    // An idle window polls answered keys until their release, except while injected input holds them.
    // The pass asks for it (`begin`): egui drops a request made before the pass starts.
    let polls = |key, typed: Option<egui::Key>| {
        !injected_holds_key(ctx, viewport, key, typed)
            && !reads.iter().any(|read| read.viewport == viewport && read.key.to_egui() == key && !read.answered)
    };
    let first_poll = first_presses.iter().any(|&(key, typed)| polls(key, typed));
    if first_poll || pressed.iter().enumerate().any(|(at, (key, typed))| !matched.contains(&(at, true)) && polls(*key, *typed)) {
        PerViewport::<Record>::with(ctx, viewport, |record| record.poll_keys = true);
    }
    // A modal layer in another viewport drops presses but keeps releases. The key stage clears released keys from
    // both `pressed` and `down` there, so only real releases run under the modal.
    if overlay::modal_elsewhere(ctx, viewport) {
        return changed;
    }
    // A new hold starts its history over; a current down answer also belongs to this press. Live repeats keep the
    // history, including native repeats whose repeat flag is still false before egui processes them.
    let reads = shared(ctx, |shared| {
        shared.system_keys.retain(|read| {
            read.viewport != viewport
                || !first_presses.iter().any(|(key, _)| *key == read.key.to_egui())
                || (read.answered && read.seen_down && read.up_reads == 0)
        });
        shared.system_keys.clone()
    });
    let modifiers = ctx.input_for(viewport, |state| state.modifiers);
    let mut released = Vec::new();
    for (at, &(key, typed)) in pressed.iter().enumerate() {
        let up = reads.iter().any(|read| read.viewport == viewport && read.key.to_egui() == key && read.seen_down && read.up_reads >= KEY_UP_READS);
        let carried = matched.iter().any(|(held, _)| *held == at);
        if !up || carried || injected_holds_key(ctx, viewport, key, typed) {
            continue;
        }
        PerViewport::<Record>::with(ctx, viewport, |record| record.released_keys.push((key, typed)));
        released.push(raw_input::Arrived { event: raw_input::key_release_of(key, typed, modifiers), at: None, reported: None });
    }
    if released.is_empty() {
        return changed;
    }
    events.splice(0..0, released);
    true
}

/// Whether injected input holds the physical key or its typed key in `viewport`.
fn injected_holds_key(ctx: &Context, viewport: ViewportId, key: egui::Key, typed: Option<egui::Key>) -> bool {
    injected::held_key(ctx, viewport, key) || typed.is_some_and(|typed| injected::held_key(ctx, viewport, typed))
}

/// The system's bit of an egui pointer button.
fn held_of(button: egui::PointerButton) -> HeldButtons {
    match button {
        egui::PointerButton::Primary => HeldButtons::PRIMARY,
        egui::PointerButton::Secondary => HeldButtons::SECONDARY,
        egui::PointerButton::Middle => HeldButtons::MIDDLE,
        egui::PointerButton::Extra1 => HeldButtons::EXTRA1,
        egui::PointerButton::Extra2 => HeldButtons::EXTRA2,
    }
}

/// Follows in `contact` the touch contact that egui turns into the pointer, from `events`: egui makes the contact that
/// starts while no other one is the pointer into the pointer, and the pointer contact ends when that contact ends or
/// is canceled, or when the primary press is released. Returns whether the pointer contact is down.
fn follow_touch<'a>(events: impl IntoIterator<Item = &'a egui::Event>, contact: &mut Option<egui::TouchId>) -> bool {
    for event in events {
        match event {
            egui::Event::Touch { id, phase, .. } => match phase {
                egui::TouchPhase::Start if contact.is_none() => *contact = Some(*id),
                egui::TouchPhase::End | egui::TouchPhase::Cancel if *contact == Some(*id) => *contact = None,
                _ => {}
            },
            // The release of the contact's press ends the contact where its end did not arrive, before a mouse press
            // later in the same input.
            egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: false, .. } => *contact = None,
            _ => {}
        }
    }
    contact.is_some()
}

/// Follows the pointer touch contact of `viewport` through `events`, in the input hook before the key stage while a
/// modal layer in another viewport blocks `viewport`: the modal drops the touch events there, and a contact that
/// started before the modal opened would otherwise keep the primary press from being released (H4). A contact that
/// starts under the modal is kept only when the canvas the modal leaves open admits its press ([`input_hook`]).
pub(crate) fn follow_contact_under_modal(ctx: &Context, viewport: ViewportId, events: &[crate::runtime::egui::input::Arrived]) {
    PerViewport::<Record>::with(ctx, viewport, |record| {
        record.touch_before = Some(record.touch);
        follow_touch(events.iter().map(|arrived| &arrived.event), &mut record.touch);
    });
}

/// The least change of an inner size, in points, that counts as a resize: far under one physical pixel at any scale
/// (a quarter point at 400 %), far over the float rounding of a size the platform reports again in points from its
/// pixels as the window moves (290.4 coming back as 290.40002 at 125 %).
const RESIZE_LEAST: f32 = 0.05;

/// Whether a window's inner size changed from `before` to `now` by more than float rounding.
fn size_changed(before: egui::Vec2, now: egui::Vec2) -> bool {
    (before.x - now.x).abs() > RESIZE_LEAST || (before.y - now.y).abs() > RESIZE_LEAST
}

/// H4, in the input hook. The OS takes the button release of a move or resize it runs, so the press stays down in
/// egui and every later press is lost. Two cases end it with a release of the primary button, in any chrome: a move
/// or resize [`act`] handed the OS, when the input brings no release of its own (where the OS sends one, a second
/// would turn into a click), once the system tells the button is up, or where it does not tell, on the first input
/// after the hand-off; and, where the OS resizes undecorated windows from their edges
/// ([`Caps::OS_RESIZES_UNDECORATED`]), a size change of a window the OS may resize under a held primary press (the
/// size of a window that is not resizable is the app's own). While the OS runs a tracked move
/// ([`Caps::OS_MOVES_TRACKED`]) it sends no key events, so every window's modifiers are the system's command modifier
/// alone. A wheel turn with no pointer egui knows of is placed at the system pointer ([`locate_wheel`]). A button the
/// system reports up that egui still holds, in a frame with no button event and with no injected step holding it, is
/// released once, at the pointer's last position in the frame: the window never received its release, and a release at
/// the press position would be a click. Where the system tells nothing, nothing is released. The primary press of a
/// touch contact, which egui makes from a touch or a pen on a touch screen or a pen tablet, is not released while the
/// contact is down: the system's mouse button state does not include it. Reads only the raw input, the system's
/// pointer, button and modifier state, the injected holds and the viewport's record. Returns whether it added an event.
pub(crate) fn input_hook(ctx: &Context, input: &mut RawInput) -> bool {
    let viewport = input.viewport_id;
    replay_caption_events(ctx, viewport, input);
    let located = locate_wheel(ctx, input);
    let base = base_shell(ctx);
    let undecorated = base.caps.contains(Caps::OS_RESIZES_UNDECORATED) && window_info(ctx, viewport, &base).chrome == WindowChrome::Integrated;
    let size = viewports::inner_size_in(input, viewport);
    let pass = pass::pass_nr(ctx, viewport);
    let os_released =
        input.events.iter().any(|event| matches!(event, egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: false, .. }));
    let no_button_event = !input.events.iter().any(|event| matches!(event, egui::Event::PointerButton { .. }));
    let (buttons, command, tracked) = shared(ctx, |shared| (shared.system_buttons, shared.system_command, shared.tracked_move));
    let primary_held = buttons.is_some_and(|held| held.contains(HeldButtons::PRIMARY));
    if tracked.is_some()
        && let Some(command) = command
    {
        let mac = base.os == Os::Mac;
        let modifiers = egui::Modifiers { command, mac_cmd: command && mac, ctrl: command && !mac, ..egui::Modifiers::NONE };
        input.events.push(egui::Event::ModifiersChanged(modifiers));
    }
    // Under a modal in another viewport the contact was followed before the key stage, on every event of the input.
    let modal_elsewhere = overlay::modal_elsewhere(ctx, viewport);
    let touching = PerViewport::<Record>::with(ctx, viewport, |record| {
        if modal_elsewhere { record.touch.is_some() } else { follow_touch(&input.events, &mut record.touch) }
    });
    let lost: Vec<egui::PointerButton> = match buttons {
        Some(held) if no_button_event => {
            let down = PerViewport::<Record>::with(ctx, viewport, |record| record.buttons_down.clone());
            down.into_iter().filter(|button| let_go_by_system(ctx, viewport, Some(held), *button, touching)).collect()
        }
        _ => Vec::new(),
    };
    let (released, handed_off) = PerViewport::<Record>::with(ctx, viewport, |record| {
        let resized =
            record.resizable != Some(false) && matches!((record.last_inner_size, size), (Some(before), Some(now)) if size_changed(before, now));
        record.last_inner_size = size.or(record.last_inner_size);
        let handed_off = record.handoff.is_some_and(|handoff| handoff.released.is_none() && handoff.pass < pass) && (!primary_held || os_released);
        if handed_off {
            record.handoff = record.handoff.map(|handoff| HandOff { released: Some(pass), ..handoff });
        }
        let primary = egui::PointerButton::Primary;
        record.synthesized_releases.clear();
        // A lost primary release already ends the press.
        let release = record.buttons_down.contains(&primary) && !lost.contains(&primary) && ((undecorated && resized) || handed_off) && !os_released;
        if !lost.is_empty() {
            let at = input
                .events
                .iter()
                .rev()
                .find_map(|event| match event {
                    egui::Event::PointerMoved(pos) => Some(*pos),
                    _ => None,
                })
                .or(record.last_pos)
                .unwrap_or(Pos2::ZERO);
            for button in &lost {
                raw_input::push_release(input, *button, at);
                record.synthesized_releases.push(*button);
            }
        }
        if release {
            raw_input::push_release(input, primary, record.last_pos.unwrap_or(Pos2::ZERO));
            record.synthesized_releases.push(primary);
        }
        raw_input::follow_buttons(&input.events, &mut record.buttons_down, &mut record.last_pos);
        // The pointer contact holds only a primary press that reached the window: a release of the press ends the
        // contact where its end did not arrive, and a contact whose press a menu or a modal took is not followed.
        if !record.buttons_down.contains(&primary) {
            record.touch = None;
        }
        (release || !lost.is_empty(), handed_off)
    });
    if handed_off && tracked == Some(viewport) {
        shared(ctx, |shared| shared.tracked_move = None);
    }
    let buttons: Vec<_> = input
        .events
        .iter()
        .filter_map(|event| match event {
            egui::Event::PointerButton { button, pressed: true, .. } => Some(*button),
            _ => None,
        })
        .collect();
    if !buttons.is_empty() {
        let at = (pass::root_frame_nr(ctx), pass::pass_nr(ctx, ViewportId::ROOT));
        shared(ctx, |shared| {
            shared.presses.retain(|(_, _, (frame, _))| frame + 1 >= at.0);
            shared.presses.extend(buttons.into_iter().map(|button| (viewport, button, at)));
        });
        if viewport != ViewportId::ROOT {
            crate::runtime::inputs::bump_in(ctx, ViewportId::ROOT, crate::runtime::inputs::Input::Press);
            repaint::request_of(ctx, ViewportId::ROOT);
        }
    }
    released || located
}

/// The buttons whose releases the input hook added to the running viewport's events in this pass.
pub(crate) fn synthesized_releases(ctx: &Context) -> Vec<egui::PointerButton> {
    PerViewport::<Record>::with(ctx, pass::current_viewport(ctx), |record| record.synthesized_releases.clone())
}

/// #1518: after the user switches back to a window, the platform sends no pointer move until the mouse moves, so a
/// wheel turn finds no pointer and scrolls nothing. When `input` turns the wheel, brings no pointer move or leave of its
/// own, and egui knows no pointer in the viewport, a move to the system pointer (read in [`set_input`]) goes before
/// the wheel, where that pointer lies inside the window. It acts on this input's own wheel event only: a rerun pass of
/// the frame has no events, and the next pass knows the pointer, so the move is added once. Returns whether it added it.
fn locate_wheel(ctx: &Context, input: &mut RawInput) -> bool {
    let wheel = input.events.iter().any(|event| matches!(event, egui::Event::MouseWheel { .. }));
    let moved = input.events.iter().any(|event| matches!(event, egui::Event::PointerMoved(_) | egui::Event::PointerGone));
    if !wheel || moved {
        return false;
    }
    let viewport = input.viewport_id;
    // egui pushes the viewport after this hook, so its pointer is read by id.
    if ctx.input_for(viewport, |state| state.pointer.latest_pos()).is_some() {
        return false;
    }
    let Some(inner) = input.viewports.get(&viewport).and_then(|info| info.inner_rect) else { return false };
    let Some(desktop) = shared(ctx, |shared| shared.system_pointer) else { return false };
    let local = Pos2::ZERO + (desktop - inner.min);
    if !Rect::from_min_size(Pos2::ZERO, inner.size()).contains(local) {
        return false;
    }
    input.events.insert(0, egui::Event::PointerMoved(local));
    true
}

/// Whether the app runs a windowless root (`InstallSpec::windowless_root`): the root has no OS window.
#[doc(hidden)]
pub fn windowless_root(ctx: &Context) -> bool {
    root::windowless(ctx)
}

/// Whether `viewport` showed a document window ([`WindowSpec::document`]).
pub(crate) fn is_document(ctx: &Context, viewport: ViewportId) -> bool {
    PerViewport::<Record>::with_existing(ctx, viewport, |record| record.kind == Some(WindowKind::Document)).unwrap_or(false)
}

/// The begin hook (H5), where the viewport is current: refreshes its window info, and raises the modal's window
/// when the input hook dropped a press under a modal in another viewport, or when this viewport gained focus while
/// a modal in another viewport blocks it (the modal's window then comes forward with the window the user clicked).
pub(crate) fn begin(ctx: &Context) {
    let viewport = pass::current_viewport(ctx);
    root::flush(ctx);
    // A viewport's first pass has no previous facts and is not a focus gain.
    let had_focus_before = PerViewport::<Record>::with(ctx, viewport, |record| record.facts.map(|facts| facts.focused));
    let mut facts = viewports::current(ctx);
    if viewport == ViewportId::ROOT {
        facts.zoom = shared(ctx, |shared| shared.input_zoom);
    }
    refresh(ctx, viewport, facts);
    let frame = pass::root_frame_nr(ctx);
    PerViewport::<Record>::with(ctx, viewport, |record| record.facts_frame = Some(frame));
    viewport::take_pending_focus_return(ctx, viewport, &facts);
    let title = PerViewport::<Record>::with(ctx, viewport, |record| {
        (facts.focus_reported && std::mem::take(&mut record.announce_focus)).then(|| record.title.clone()).flatten()
    });
    if let Some(title) = title {
        crate::runtime::access::announce(ctx, title, crate::runtime::access::Politeness::Polite);
    }
    reshow_cursor(ctx, viewport);
    if PerViewport::<Record>::with(ctx, viewport, |record| std::mem::take(&mut record.poll_keys)) {
        repaint::request_after(ctx, viewport, KEY_POLL_SECONDS);
    }
    let gained_focus = facts.focused && had_focus_before == Some(false);
    if (overlay::take_dropped_press(ctx, viewport) || gained_focus)
        && let Some(modal) = blocking_modal(ctx)
    {
        act(ctx, modal, WindowAction::Focus);
    }
}

/// The window whose app-modal layer blocks the running viewport: one other than it with a modal open. `None`
/// when no app-modal is open or the only one is in this window. A blocked window drops presses and keys (H5),
/// shows the blocked cursor and refuses to close.
pub(crate) fn blocking_modal(ctx: &Context) -> Option<ViewportId> {
    overlay::modal_viewport(ctx, pass::current_viewport(ctx))
}

/// Whether container `id`'s viewport mount, opening as `spec` says, shows in an OS window of its own this pass: OS
/// viewports are available, and the window it opens from is neither full screen nor, on Wayland, maximized. A window
/// opened over such a window covers it; the compositor then sends the covered window no frames, and the immediate
/// viewport, drawn inside them, freezes. Otherwise the mount shows its fallback layer in the opener. A spec that opens
/// over a full-screen window ([`WindowSpec::over_full_screen`]) needs only the viewports: it stands beside its opener,
/// usually on another display.
///
/// It reads only this pass's facts, so the mount, the body (which runs inside the child's pass) and the window steps
/// agree within a pass.
pub(crate) fn mount_window(ctx: &Context, id: Id, spec: Option<&WindowSpec>) -> bool {
    if spec.is_some_and(|spec| spec.over_full_screen) {
        return WindowHost::of(ctx).viewports_available();
    }
    let current = pass::current_viewport(ctx);
    let opener = if current == viewports::viewport_id(id) { viewports::parent(ctx) } else { current };
    opens_over(ctx, opener)
}

/// Whether the viewport mount `id` opening as `spec` shows in an OS window of its own whose frame, title bar included,
/// the OS draws. A mount without a spec takes its frame by rank and is not counted.
pub(crate) fn os_title_bar(ctx: &Context, id: Id, spec: Option<&WindowSpec>) -> bool {
    spec.is_some_and(|spec| spec::frame_of_spec(ctx, spec).0 == WindowChrome::Native) && mount_window(ctx, id, spec)
}

/// Whether a viewport mount opened from `opener`'s window shows in an OS window of its own: the rule of
/// [`mount_window`].
fn opens_over(ctx: &Context, opener: ViewportId) -> bool {
    if !WindowHost::of(ctx).viewports_available() {
        return false;
    }
    let shell = shell_of(ctx, opener);
    let covers = match shell.window.state {
        WindowState::Fullscreen => true,
        WindowState::Maximized => shell.backend == Backend::Wayland,
        _ => false,
    };
    !covers
}

pub(crate) fn next_tool_window(owner: ViewportId, current: ViewportId, tools: &[ViewportId], forward: bool) -> Option<ViewportId> {
    if tools.is_empty() {
        return None;
    }
    let at = tools.iter().position(|tool| *tool == current);
    match (at, forward) {
        (None, true) => tools.first().copied(),
        (None, false) => tools.last().copied(),
        (Some(at), true) => Some(tools.get(at + 1).copied().unwrap_or(owner)),
        (Some(0), false) => Some(owner),
        (Some(at), false) => tools.get(at - 1).copied(),
    }
}

/// The window Ctrl+F6 focuses from `current`: [`next_tool_window`], or `None` when a modal blocks that window. The
/// owner is not among `tools`, so a tool window that holds a modal over it is skipped while the owner stays blocked.
pub(crate) fn tool_window_focus_target(
    owner: ViewportId,
    current: ViewportId,
    tools: &[ViewportId],
    forward: bool,
    blocked: impl Fn(ViewportId) -> bool,
) -> Option<ViewportId> {
    next_tool_window(owner, current, tools, forward).filter(|viewport| !blocked(*viewport))
}

pub(crate) fn cycle_tool_window(ctx: &Context, current: ViewportId, forward: bool) {
    if overlay::modal_viewport(ctx, current).is_some() {
        return;
    }
    let windows = if crate::runtime::frame::in_pass(ctx) && pass::current_viewport(ctx) == ViewportId::ROOT {
        tool_windows_in(ctx, &shared(ctx, |shared| shared.shown.clone()))
    } else {
        shared(ctx, |shared| shared.tool_windows.clone())
    };
    let (owner, tools) = tool_window_targets(current, &windows, |tool| {
        PerViewport::<Record>::with(ctx, tool, |record| record.hidden) || overlay::modal_viewport(ctx, tool).is_some()
    });
    let blocked = |viewport| overlay::modal_viewport(ctx, viewport).is_some();
    if let Some(viewport) = tool_window_focus_target(owner, current, &tools, forward, blocked) {
        // The user moved the focus: a palette shown again keeps it, and no focus is on its way back.
        PerViewport::<Record>::with(ctx, viewport, |record| {
            record.announce_focus = true;
            record.focus_back = None;
        });
        shared(ctx, |shared| {
            shared.focus_returning.clear();
            shared.focus_return_pending.clear();
        });
        act(ctx, viewport, WindowAction::Focus);
    }
}

pub(crate) fn tool_window_owner(mut viewport: ViewportId, windows: &[(ViewportId, ViewportId)]) -> ViewportId {
    for _ in windows {
        let Some((owner, _)) = windows.iter().find(|(_, tool)| *tool == viewport) else { break };
        viewport = *owner;
    }
    viewport
}

/// The document window that `current` belongs to, and the tool windows that Ctrl+F6 moves through from it. Ownership
/// follows every open link in `windows`, hidden tool windows included; `skip` leaves a window out of the targets only.
pub(crate) fn tool_window_targets(
    current: ViewportId,
    windows: &[(ViewportId, ViewportId)],
    skip: impl Fn(ViewportId) -> bool,
) -> (ViewportId, Vec<ViewportId>) {
    let owner = tool_window_owner(current, windows);
    let tools = windows.iter().filter(|(_, tool)| tool_window_owner(*tool, windows) == owner && !skip(*tool)).map(|(_, tool)| *tool).collect();
    (owner, tools)
}

/// Records each `(owner, tool, hidden)` as an open tool window and returns the links [`tool_windows_in`] collects.
#[cfg(feature = "suite")]
pub(crate) fn tool_window_links(ctx: &Context, tools: &[(ViewportId, ViewportId, bool)]) -> Vec<(ViewportId, ViewportId)> {
    for (owner, tool, hidden) in tools {
        PerViewport::<Record>::with(ctx, *tool, |record| {
            record.kind = Some(WindowKind::Tool);
            record.owner = Some(*owner);
            record.hidden = *hidden;
        });
    }
    let shown: Vec<_> = tools.iter().map(|(_, tool, _)| *tool).collect();
    tool_windows_in(ctx, &shown)
}

fn tool_windows_in(ctx: &Context, shown: &[ViewportId]) -> Vec<(ViewportId, ViewportId)> {
    shown
        .iter()
        .filter_map(|viewport| {
            PerViewport::<Record>::with(ctx, *viewport, |record| {
                record.owner.filter(|_| record.kind == Some(WindowKind::Tool) && record.opener.is_none()).map(|owner| (owner, *viewport))
            })
        })
        .collect()
}

/// Where the layers opened in a palette window show: in popup windows of their own, placed in desktop points.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PopupRoom {
    /// The palette window's inner top-left corner in desktop points: the origin of its viewport's points.
    pub origin: Pos2,
    /// The room its layers may take, in its viewport's points: the work area of the monitor the window is on, or where
    /// no monitor is listed, the area the app's windows other than popups span.
    pub room: Rect,
}

/// The room of the layers opened in the running viewport when it is a palette window (a dock window or a popup
/// window, both at [`WindowLevel::Palette`]) that opens OS windows ([`opens_over`]) where the platform places them:
/// every such layer shows in a popup window of its own. `None` in every other window, whose layers stay in it. A
/// document window at the palette level (a floating document kept above the main window) is as large as a document
/// view, so its layers stay in it, as at the normal level.
pub(crate) fn popup_room(ctx: &Context) -> Option<PopupRoom> {
    let viewport = pass::current_viewport(ctx);
    if !base_shell(ctx).window_positions() || !opens_over(ctx, viewport) || is_document(ctx, viewport) {
        return None;
    }
    let facts = PerViewport::<Record>::with_existing(ctx, viewport, |record| record.facts.filter(|_| record.level == Some(WindowLevel::Palette)))??;
    let origin = facts.inner?.min;
    // The window's points are its pixels over its scale and the interface zoom.
    let scale = (host::scale_of(ctx, &facts).unwrap_or(1.0) * ctx.zoom_factor()).max(f32::EPSILON);
    let work = host::monitor_of(ctx, &facts).map(|monitor| {
        let (pos, size) = monitor.work_px.unwrap_or((monitor.pos_px, monitor.size_px));
        let min = Pos2::new(pos[0] as f32, pos[1] as f32) / scale;
        Rect::from_min_size(min, Vec2::new(size[0] as f32, size[1] as f32) / scale)
    });
    // The popup windows themselves don't count: a popup's room never depends on where a popup stands.
    let spanned = || {
        let popup = |viewport: ViewportId| PerViewport::<Record>::with_existing(ctx, viewport, |record| record.opener.is_some()).unwrap_or(false);
        viewports::reported(ctx)
            .iter()
            .filter(|(viewport, _)| !popup(*viewport))
            .filter_map(|(_, facts)| facts.inner)
            .fold(Rect::NOTHING, Rect::union)
    };
    let room = work.unwrap_or_else(spanned).translate(-origin.to_vec2());
    Some(PopupRoom { origin, room })
}

/// Whether a primary press landed, in this root frame (or in the last one, unless the popup window `appeared` in
/// this one), in a window of the app other than the running viewport (the popup's opener, whose own presses its layer
/// stack judges), the windows in `family` (the popup window and the windows of the layers in its family) and the popup
/// windows opened from any of them.
pub(crate) fn pressed_elsewhere(ctx: &Context, family: &[ViewportId], appeared: bool) -> bool {
    let opener = pass::current_viewport(ctx);
    let frame = pass::root_frame_nr(ctx);
    let presses = shared(ctx, |shared| shared.presses.clone());
    presses
        .into_iter()
        .filter(|(_, button, (at, _))| *button == egui::PointerButton::Primary && (*at == frame || (!appeared && at + 1 == frame)))
        .any(|(viewport, _, _)| {
            if viewport == opener {
                return false;
            }
            // A press in a popup window opened from the popup, or in the window of a layer its family adopted, is
            // inside its family.
            !family.iter().any(|window| in_family(ctx, viewport, *window))
        })
}

/// Whether a press after the layer `id` of `window` opens lands outside that window and its popup windows.
/// `any_button` includes secondary and middle presses.
pub(crate) fn pressed_outside_window(ctx: &Context, id: Id, window: ViewportId, any_button: bool) -> bool {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Press);
    let Some(opened) = overlay::appeared_at(ctx, id) else { return false };
    let frame = pass::root_frame_nr(ctx);
    let presses = shared(ctx, |shared| shared.presses.clone());
    // A press carries the root's pass, the layer the pass of its own window: in the root the two order within a
    // frame, in another window only the root frames do. There a press counts from the frame after the layer
    // appeared, so the press that opened it (or any earlier one) never closes it.
    let after = |at: (u64, u64)| if window == ViewportId::ROOT { at > opened } else { at.0 > opened.0 };
    presses.into_iter().any(|(viewport, button, at)| {
        after(at)
            && (at.0 == frame || at.0 + 1 == frame)
            && (any_button || button == egui::PointerButton::Primary)
            && !in_family(ctx, viewport, window)
    })
}

/// Whether `viewport`'s window is `window` or a popup window opened from it, at any depth.
fn in_family(ctx: &Context, viewport: ViewportId, window: ViewportId) -> bool {
    let mut at = Some(viewport);
    while let Some(shown) = at {
        if shown == window {
            return true;
        }
        at = PerViewport::<Record>::with_existing(ctx, shown, |record| record.opener).flatten();
    }
    false
}

/// Whether no window of the app has focus, as the last root frame's windows reported ([`follow_activity`]).
pub(crate) fn app_away(ctx: &Context) -> bool {
    shared(ctx, |shared| shared.app.away)
}

/// Refuses the close request of the running viewport while an app-modal layer blocks it, and raises the modal's
/// window. True when it refused.
fn refuse_close_under_modal(ctx: &Context) -> bool {
    let Some(modal) = blocking_modal(ctx) else { return false };
    if root::windowless(ctx) && pass::current_viewport(ctx) == ViewportId::ROOT {
        // A close that ends a windowless root for its last document window is asked again once the modal is gone.
        shared(ctx, |shared| shared.end_pending |= !shared.had_documents);
    }
    viewports::cancel_close(ctx);
    act(ctx, modal, WindowAction::Focus);
    true
}

/// The compositor owns the pointer during an OS move or resize and sets its own cursor, and egui-winit only sends a
/// cursor that changed, so afterwards the window keeps the compositor's cursor. On the first pointer motion after the
/// hand-off's press was ended, asks for the default cursor for one pass, so the cursor the pointer is over is sent
/// again on the next.
fn reshow_cursor(ctx: &Context, viewport: ViewportId) {
    if !ctx.input(|input| input.events.iter().any(|event| matches!(event, egui::Event::PointerMoved(_)))) {
        return;
    }
    let pass = pass::pass_nr(ctx, viewport);
    let due = PerViewport::<Record>::with(ctx, viewport, |record| match record.handoff {
        Some(HandOff { released: Some(released), .. }) if released < pass => record.handoff.take().is_some(),
        _ => false,
    });
    if due {
        cursor::request(ctx, Cursor::System(CursorIcon::Default), CursorPriority::Drag);
        ctx.request_repaint_of(viewport);
    }
}

/// The end hook: sets the window's `movable` flag, keeps the root window's placement, writes a changed placement store
/// once a second, and drops the close requests the viewport mounts did not take in this frame.
pub(crate) fn end(ctx: &Context) {
    publish_regions(ctx, pass::current_viewport(ctx));
    sync_movable(ctx);
    if pass::current_viewport(ctx) != ViewportId::ROOT {
        return;
    }
    shared(ctx, |shared| shared.close_requests.clear());
    follow_documents(ctx);
    follow_activity(ctx);
    follow_overlays(ctx);
    follow_layout(ctx, viewports::current(ctx).focused);
    // The root window's placement is the app's `main` entry; a windowless root has no window to place.
    if !root::windowless(ctx) && shared(ctx, |shared| shared.store.is_some()) {
        record_placement(ctx, ViewportId::ROOT, craft_window::restore::MAIN, &viewports::current(ctx));
    }
    flush_store(ctx);
}

/// A root close the focused field's typed text has to reach the app before.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum CloseCommit {
    #[default]
    None,
    /// The close was put off while the drafts commit in the passes of these viewports, which held them; the next root
    /// frame asks again.
    Deferred(Vec<ViewportId>),
    /// The close was asked again with the draft committed: the OS close an app's `Close` sends asks without a delay.
    Asked,
    /// The app let the close asked again go, and [`let_close`] asked the window to close in the root frame with this
    /// number: the OS close that follows has been decided already, so the app's close decision does not run again.
    Let(u64),
}

/// The root frames after [`let_close`] within which the OS close it asks for counts as the one the app let go.
const LET_FRAMES: u64 = 2;

/// Whether the root window was asked to close and nothing has cancelled it yet. Valid in the app's `logic`, which
/// eframe runs while the window is minimized or hidden too. A close that finds a text field in focus is put off by one
/// frame: its typed text commits in this frame's pass and the request comes back in the next, so the app's decision
/// sees the draft in its document.
#[doc(hidden)]
pub fn root_close_requested(ctx: &Context) -> bool {
    if pass::current_viewport(ctx) != ViewportId::ROOT || blocking_modal(ctx).is_some() {
        return false;
    }
    let asked = root_close_asked(ctx);
    match shared(ctx, |shared| shared.close_commit.clone()) {
        // No pass has applied a commit yet (a hidden window runs only `logic`): the document lacks the draft.
        CloseCommit::Deferred(held) if held.iter().any(|&viewport| crate::runtime::focus::commit_pending_in(ctx, viewport)) => false,
        CloseCommit::Deferred(_) => {
            shared(ctx, |shared| shared.close_commit = CloseCommit::Asked);
            true
        }
        CloseCommit::Asked if asked => {
            shared(ctx, |shared| shared.close_commit = CloseCommit::None);
            true
        }
        // The close `let_close` asked for: the app already decided on it, so it goes on without a second decision.
        CloseCommit::Let(at) if asked && ctx.cumulative_frame_nr() <= at + LET_FRAMES => {
            shared(ctx, |shared| shared.close_commit = CloseCommit::None);
            false
        }
        _ if asked && !draft_holders(ctx).is_empty() => {
            let holders = draft_holders(ctx);
            for &holder in &holders {
                crate::runtime::focus::commit_focused_in(ctx, holder);
            }
            viewports::cancel_close(ctx);
            // A hidden or minimized window runs no pass to commit the draft in: it is shown for one. A windowless root
            // never shows: each document window that holds a draft runs the pass.
            if root::windowless(ctx) {
                // A minimized or hidden document window runs no pass either: it is shown for one.
                let reported = viewports::reported(ctx);
                for &holder in &holders {
                    let hidden = reported.iter().any(|(viewport, facts)| *viewport == holder && (facts.minimized || !facts.visible));
                    if hidden {
                        viewports::raise(ctx, holder);
                    } else {
                        repaint::request_of(ctx, holder);
                    }
                }
            } else if viewports::current(ctx).visible {
                for &holder in &holders {
                    repaint::request_of(ctx, holder);
                }
            } else {
                viewports::raise(ctx, ViewportId::ROOT);
            }
            shared(ctx, |shared| shared.close_commit = CloseCommit::Deferred(holders));
            false
        }
        _ => asked,
    }
}

/// The viewports whose focus holds typed text a root close has to commit first: the root's own, or for a windowless
/// root every document window that holds a draft, the ones a deactivation left it in included.
fn draft_holders(ctx: &Context) -> Vec<ViewportId> {
    if !root::windowless(ctx) {
        let holder = root::target(ctx, ViewportId::ROOT);
        return if crate::runtime::focus::draft_held_in(ctx, holder) { vec![holder] } else { Vec::new() };
    }
    viewports::reported(ctx)
        .into_iter()
        .map(|(viewport, _)| viewport)
        .filter(|&viewport| crate::runtime::focus::draft_held_in(ctx, viewport))
        .collect()
}

/// Closes the root window for a close [`root_close_requested`] asked again after its delay, which no OS request
/// carries: the app let it close, so the window is asked to close once more.
#[doc(hidden)]
pub fn let_close(ctx: &Context) {
    if !root_close_asked(ctx) && shared(ctx, |shared| shared.close_commit == CloseCommit::Asked) {
        let frame = ctx.cumulative_frame_nr();
        shared(ctx, |shared| shared.close_commit = CloseCommit::Let(frame));
        viewports::close(ctx, ViewportId::ROOT);
    }
}

/// Whether the OS asked the root window to close and nothing has cancelled it yet, whatever an app-modal layer in
/// another window says.
fn root_close_asked(ctx: &Context) -> bool {
    pass::current_viewport(ctx) == ViewportId::ROOT && viewports::current(ctx).close_requested && !viewports::close_cancelled(ctx)
}

/// Keeps the root window open and brings it forward, so the app can ask before it closes. The focused field's typed
/// text commits in the next pass, so the next close request finds the document modified.
#[doc(hidden)]
pub fn hold_close(ctx: &Context) {
    // A close asked again after its delay already committed the draft
    if shared(ctx, |shared| std::mem::take(&mut shared.close_commit)) != CloseCommit::Asked {
        let target = root::target(ctx, ViewportId::ROOT);
        crate::runtime::focus::commit_focused_in(ctx, target);
        for holder in draft_holders(ctx).into_iter().filter(|&holder| holder != target) {
            crate::runtime::focus::commit_focused_in(ctx, holder);
            repaint::request_of(ctx, holder);
        }
    }
    viewports::cancel_close(ctx);
    viewports::raise(ctx, ViewportId::ROOT);
}

/// The end of the app with its last document window: a windowless root has no window of its own for the user to close,
/// so when the last document window of a root frame is gone after one was shown, the root is asked to close and the
/// app's close decision runs as for any quit. The ask waits while an app-modal layer in another window blocks the root's
/// close, and is made again if such a layer refused it; a document window that shows again first cancels it.
fn follow_documents(ctx: &Context) {
    if !root::windowless(ctx) {
        return;
    }
    let documents = shared(ctx, |shared| shared.shown.clone()).into_iter().any(|viewport| is_document(ctx, viewport));
    let blocked = blocking_modal(ctx).is_some();
    let due = shared(ctx, |shared| {
        let ended = std::mem::replace(&mut shared.had_documents, documents) && !documents;
        shared.end_pending = !documents && (shared.end_pending || ended);
        shared.end_pending && !blocked
    });
    if due {
        shared(ctx, |shared| shared.end_pending = false);
        viewports::close(ctx, ViewportId::ROOT);
    }
}

/// The close path of the root window, for the app's `logic`: a close request goes to the platform quit where the
/// platform has one (the window stays for the quit to close); otherwise egui goes on as it would. Call it last in
/// `logic`, after the app's own close decision, so it sees the decision's `CancelClose`. It belongs in `logic`
/// because eframe runs no UI pass for a minimized or hidden window and closes it itself; on macOS that close is the
/// Touch Bar crash `craft_quit` exists to avoid. `app::run` calls it; apps that call `install` themselves do too.
pub fn logic(ctx: &Context) {
    if root_close_asked(ctx) && !refuse_close_under_modal(ctx) && craft_quit::quit() {
        viewports::cancel_close(ctx);
    }
}

/// Sets the `movable` flag of the running viewport's OS window from this pass's [`viewports::movable`]: the one place
/// AppKit's flag is set, after the window's UI has run. A window is told apart by its viewport: the key window is the one
/// whose viewport has focus, so an unfocused viewport is left as it is. AppKit is only called when the flag changes.
/// Only a macOS window with a full-size content view has a flag to set; elsewhere this does nothing. A window whose
/// move the app runs (`Overlay::moved_by_app`) keeps AppKit's own flag: AppKit moves it for the move's hand-off and
/// resizes it from its edges only while it is movable.
fn sync_movable(ctx: &Context) {
    if !viewports::current(ctx).focus_reported {
        return;
    }
    let movable = viewports::movable(ctx);
    let viewport = pass::current_viewport(ctx);
    PerViewport::<Record>::with(ctx, viewport, |record| {
        if !record.moved_by_app && record.movable_applied != Some(movable) {
            craft_window::mac::set_movable(movable, &mut record.movable_applied);
        }
    });
}

/// Writes a changed placement store to its file at most every [`FLUSH_SECONDS`], on a thread of its own: the write
/// syncs the file to the disk, which held a pass 10-400 ms once a second while the window was being resized
/// (photocraft#20682). One write is in flight at a time; once it has finished, the store learns which change reached
/// the disk, so a change made meanwhile is written next.
#[cfg(not(target_arch = "wasm32"))]
fn flush_store(ctx: &Context) {
    let now = pass::now(ctx);
    let Some(store) = shared(ctx, |shared| shared.store.clone()) else {
        return;
    };
    // A second writer would race the one in flight for the file.
    let in_flight = shared(ctx, |shared| shared.saving.as_ref().is_some_and(|saving| !saving.is_finished()));
    if !in_flight {
        join_write(ctx, &store);
    }
    let (due, wait) = shared(ctx, |shared| {
        let wait = shared.last_flush + FLUSH_SECONDS - now;
        if in_flight || wait > 0.0 {
            return (false, wait);
        }
        shared.last_flush = now;
        (true, wait)
    });
    if !due {
        // An idle app runs no further pass on its own: one is asked for when the change can be written, so it reaches
        // the file without waiting for the next input.
        let unsaved = {
            let store = store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            store.path().is_some() && store.read_only().is_none() && store.is_dirty()
        };
        if unsaved {
            repaint::request_after(ctx, ViewportId::ROOT, wait.max(SAVE_POLL_SECONDS));
        }
        return;
    }
    let Some(pending) = store.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take_pending() else {
        return;
    };
    let generation = pending.generation;
    let write = move || craft_window::restore::write_pending(&pending).map(|()| generation);
    // A later pass learns how the write ended, or starts it again when its thread could not start, idle or not.
    match std::thread::Builder::new().name("craft-placement-save".into()).spawn(write) {
        Ok(saving) => {
            shared(ctx, |shared| shared.saving = Some(saving));
            repaint::request_after(ctx, ViewportId::ROOT, SAVE_POLL_SECONDS);
        }
        Err(error) => {
            log::warn!("window placement not saved: {error}");
            repaint::request_after(ctx, ViewportId::ROOT, FLUSH_SECONDS);
        }
    }
}

/// Waits for the placement write in flight, if any, and lets the store learn whether its change reached the disk.
#[cfg(not(target_arch = "wasm32"))]
fn join_write(ctx: &Context, store: &Mutex<Store>) {
    let Some(saving) = shared(ctx, |shared| shared.saving.take()) else {
        return;
    };
    match saving.join() {
        Ok(Ok(generation)) => store.lock().unwrap_or_else(std::sync::PoisonError::into_inner).mark_saved(generation),
        Ok(Err(error)) => log::warn!("window placement not saved: {error}"),
        Err(_) => log::warn!("window placement not saved: the write panicked"),
    }
}

/// Brings the placement file up to date before the app leaves: waits for the write in flight, then writes on the
/// calling thread a change the write interval still held back. The process ending would otherwise cut the write
/// thread off and the next start would restore an older placement. The app calls it once, from its exit hook; the
/// frames' writes stay on their thread.
#[cfg(not(target_arch = "wasm32"))]
pub fn finish_placement_writes(ctx: &Context) {
    let Some(store) = shared(ctx, |shared| shared.store.clone()) else {
        return;
    };
    join_write(ctx, &store);
    if let Err(error) = store.lock().unwrap_or_else(std::sync::PoisonError::into_inner).save() {
        log::warn!("window placement not saved: {error}");
    }
}

/// On the web there is no file to write.
#[cfg(target_arch = "wasm32")]
pub fn finish_placement_writes(_ctx: &Context) {}

/// On the web there is no file to write.
#[cfg(target_arch = "wasm32")]
fn flush_store(_ctx: &Context) {}

/// Keeps the app's state and the stacking order of its windows current from the windows' facts. A palette's window
/// level and visibility follow the state: the mounts build their viewports with the state of the moment, and a change
/// asks for the next frame. Runs at the end of the root pass, inside which every child window's pass of the frame
/// has run, so each window's focus is the one its own pass reported after its input batch. The app's windows are the
/// root's and those the mounts showed in this frame, a window opened in it included. The app is away when every one
/// of them reports that it has no focus: the batch that took focus from one window gave it to no other. A window
/// with no facts yet is unknown, and the app is not away while one is.
///
/// Once a palette has stood lowered under an app-modal layer, the modal's window is raised above it, once per modal.
/// A window that has the keyboard when a modal comes to block it drops the keys the modal needs, so the modal's window
/// takes the keyboard from it ([`focus_modal`]).
fn follow_activity(ctx: &Context) {
    let shown = shared(ctx, |shared| std::mem::take(&mut shared.shown));
    let tools = tool_windows_in(ctx, &shown);
    shared(ctx, |shared| shared.tool_windows = tools);
    // A windowless root has no window whose focus could be reported: only the shown ones count.
    let windows: Vec<ViewportId> = std::iter::once(ViewportId::ROOT).filter(|_| !root::windowless(ctx)).chain(shown).collect();
    let focus: Vec<Option<bool>> =
        windows.iter().map(|viewport| PerViewport::<Record>::with(ctx, *viewport, |record| record.facts.map(|facts| facts.focused))).collect();
    let unfocused = focus.iter().all(|focus| *focus == Some(false));
    let focused: Vec<ViewportId> = windows.iter().zip(&focus).filter(|(_, focus)| **focus == Some(true)).map(|(viewport, _)| *viewport).collect();
    let modal = overlay::app_modal_viewport(ctx);
    // A windowless root is never minimized: the app is minimized when every document window is.
    let minimized = if root::windowless(ctx) {
        let documents: Vec<bool> = windows
            .iter()
            .filter(|viewport| is_document(ctx, **viewport))
            .map(|viewport| PerViewport::<Record>::with(ctx, *viewport, |record| record.facts.is_some_and(|facts| facts.minimized)))
            .collect();
        !documents.is_empty() && documents.iter().all(|minimized| *minimized)
    } else {
        viewports::current(ctx).minimized
    };
    let now = pass::now(ctx);
    // While a closed popup window's focus is on its way back to its opener, no window has it, and the app is not away:
    // its other popups stay open and its palettes keep their level. The same holds while the focus is on its way from
    // the opener to a popup window that just opened: on macOS the opener gives it up a frame or more before the popup
    // window takes it.
    // A popup window whose platform has not said it is focused (a focus it reports as unknown) is still waiting for it.
    let reported: Vec<ViewportId> = windows
        .iter()
        .copied()
        .filter(|viewport| PerViewport::<Record>::with(ctx, *viewport, |record| record.facts.is_some_and(|facts| facts.focus_reported)))
        .collect();
    let live: Vec<ViewportId> = viewports::reported(ctx).into_iter().map(|(viewport, _)| viewport).collect();
    let handoff = shared(ctx, |shared| {
        if shared.tracked_move.is_some_and(|tracked| !windows.contains(&tracked)) {
            shared.tracked_move = None;
        }
        if !focused.is_empty() {
            shared.focus_handoff = None;
        }
        shared.focus_opening.retain(|(popup, due)| windows.contains(popup) && !reported.contains(popup) && now < *due);
        // A focus return can go to a window the app opens itself, which is not among the shown windows: every window the
        // root's input lists is still open.
        let returns = |(to, from, due): &(ViewportId, ViewportId, f64)| {
            let elsewhere = reported.iter().any(|window| window != to && window != from);
            live.contains(to) && !reported.contains(to) && !elsewhere && now < *due
        };
        shared.focus_returning.retain(&returns);
        shared.focus_return_pending.retain(&returns);
        let opening = shared.focus_opening.iter().map(|(_, due)| *due);
        let returning = shared.focus_returning.iter().map(|(_, _, due)| *due);
        shared.focus_handoff.into_iter().chain(opening).chain(returning).filter(|due| now < *due).reduce(f64::max)
    });
    if let Some(due) = handoff.filter(|_| unfocused) {
        repaint::request_after(ctx, ViewportId::ROOT, due - now);
    }
    let away = unfocused && handoff.is_none();
    let (repaint, raise) = shared(ctx, |shared| {
        shared.stacking.retain(|viewport| windows.contains(viewport) && !focused.contains(viewport));
        shared.stacking.extend(&focused);
        let app = AppState { away, modal, minimized };
        let lowered = std::mem::take(&mut shared.lowered);
        let modal_changed = app.modal != shared.app.modal;
        if modal_changed {
            shared.modal_focus = app.modal.map(|_| now + MODAL_FOCUS_WAIT);
        }
        let (step, raise) = match shared.raise {
            _ if modal_changed => (Raise::Waiting, None),
            Raise::Waiting if lowered => (Raise::Due, None),
            Raise::Due => (Raise::Done, app.modal),
            step => (step, None),
        };
        shared.raise = step;
        let changed = std::mem::replace(&mut shared.app, app) != app;
        (changed || step == Raise::Due, raise)
    });
    if let Some(modal) = raise {
        act(ctx, modal, WindowAction::Raise);
    }
    if let Some(modal) = modal {
        focus_modal(ctx, modal, &windows);
    }
    if repaint {
        ctx.request_repaint();
    }
}

/// Gives the window of `modal`, the app's top modal, the OS focus when one of `windows` that it blocks still has it
/// [`MODAL_FOCUS_WAIT`] after the modal opened; once per modal. With the focus elsewhere by then (in the modal's own
/// window, in an OS dialog, in another app) nothing is sent.
fn focus_modal(ctx: &Context, modal: ViewportId, windows: &[ViewportId]) {
    let Some(due) = shared(ctx, |shared| shared.modal_focus) else { return };
    let blocked = |viewport: ViewportId| overlay::modal_viewport(ctx, viewport) == Some(modal) && !in_family(ctx, viewport, modal);
    let wait = due - pass::now(ctx);
    if wait > 0.0 {
        if windows.iter().any(|viewport| blocked(*viewport)) {
            repaint::request_after(ctx, ViewportId::ROOT, wait);
        }
        return;
    }
    shared(ctx, |shared| shared.modal_focus = None);
    let focused = |viewport: ViewportId| {
        PerViewport::<Record>::with_existing(ctx, viewport, |record| record.facts.is_some_and(|facts| facts.focus_reported)).unwrap_or(false)
    };
    if !focused(modal) && windows.iter().any(|viewport| focused(*viewport) && blocked(*viewport)) {
        act(ctx, modal, WindowAction::Focus);
    }
}

/// The app-modal and popup layers of the root window that palette windows yield to.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PalettesYield {
    /// An app-modal layer shows, or a popup whose place on the desktop is unknown: every palette hides.
    all: bool,
    /// The desktop rects of the popup layers, in the space the app's windows share ([`host::desktop_scale_of`]): a palette whose window overlaps one hides.
    popups: Vec<Rect>,
}

impl PalettesYield {
    /// Whether a palette window at `window` (its outer rect in the same desktop space; `None` while unknown) hides.
    pub(crate) fn hides(&self, window: Option<Rect>) -> bool {
        self.all || (!self.popups.is_empty() && window.is_none_or(|window| self.popups.iter().any(|popup| popup.intersects(window))))
    }
}

/// Records the root window's app-modal and popup layers: every palette window hides while a modal shows, and a palette
/// whose window overlaps a popup hides while the popup shows, so a click on a palette cannot bring it over the layer.
/// A palette away from every popup stays shown while the user opens a menu or a flyout. The palettes' mounts hide and
/// show them as they do for the app's state ([`show_viewport`]), asked for by a repaint when it changes. Runs at the end
/// of the root pass, where the layers of the running viewport are the root's. Focus moving between the app's windows
/// does not touch it. A floating layer that takes keys only in its own focus scope (a canvas's task bar) is neither, so
/// the palettes stay.
fn follow_overlays(ctx: &Context) {
    let (modal, popups) = overlay::popups_and_modal(ctx);
    let root = viewports::current(ctx);
    let origin = root.inner.map(|inner| inner.min.to_vec2());
    let scale = host::desktop_scale_of(ctx, &root);
    let placed = |rect: Rect| {
        let desktop = rect.translate(origin.filter(|_| rect.is_positive() && rect.is_finite())?);
        Some(Rect::from_min_max(desktop.min * scale, desktop.max * scale))
    };
    let rects: Option<Vec<Rect>> = popups.into_iter().map(placed).collect();
    let shows = match rects {
        Some(popups) if !modal => PalettesYield { all: false, popups },
        _ => PalettesYield { all: true, popups: Vec::new() },
    };
    if shared(ctx, |shared| std::mem::replace(&mut shared.palettes_yield, shows.clone()) != shows) {
        ctx.request_repaint();
    }
}

/// On the root window's focus gain, re-reads the desktop's caption layout and gives the root frame the change.
fn follow_layout(ctx: &Context, focused: bool) {
    let gained = shared(ctx, |shared| {
        let gained = focused && !std::mem::replace(&mut shared.root_focused, focused);
        if !gained {
            return false;
        }
        if let Some(layouts) = &mut shared.layouts
            && layouts.on_focus()
            && let Some(Frame::Integrated(captions)) = &mut shared.root_frame
        {
            captions.layout = layouts.layout().clone();
        }
        true
    });
    if gained {
        crate::runtime::env::system::set_active(ctx, true);
    }
}
